#![no_std]
#![no_main]

use core::arch::asm;
use core::mem::offset_of;
use core::mem::size_of;
use core::panic::PanicInfo;
use core::ptr::null_mut;
use core::slice;

/// UEFI仕様のvoid*
/// C のvoid *は、「型は不明だがとりあえずメモリ上のどこかを指すアドレス」を表すポインタ
/// どのプロトコルが返るかはGUID次第なので、型を固定して書けない
type EfiVoid = u8;
/// typedef VOID *EFI_HANDLE;
/// claude: ファームウェアが内部で管理しているオブジェクト(ロード済みイメージ、デバイス、プロトコルの実体など)を表す不透明な識別子
/// claude: 中身を見ることは想定されてない
type EfiHandle = usize;
/// claude: no_stdでallocatorがないため、ヒープを使用するstringは使えない。ので、'staticとしてライフタイムをプログラム終了時までとしてヒープなしで文字列を使用している
type Result<T> = core::result::Result<T, &'static str>;

/// 結果を変数に束縛しなかった場合、警告が出るようにmust_useをつけている
#[derive(Debug, PartialEq, Eq, Copy, Clone)]
#[must_use]
#[repr(u64)]
enum EfiStatus {
    Success = 0,
}

/// UEFIアプリケーションのentry point
///
/// GOPからフレームバッファの情報を取得し、画面全体を指定した色で塗りつぶす
/// `x86_64-unknown-uefi`のリンカが`/entry:efi_main`でこのシンボルを解決するため、`no_mangle`で関数名が修飾されないように
#[unsafe(no_mangle)]
fn efi_main(_image_handle: EfiHandle, efi_system_table: &EfiSystemTable) {
    let efi_graphics_output_protocol = locate_graphic_protocol(efi_system_table).unwrap();
    let vram_addr = efi_graphics_output_protocol.mode.frame_buffer_base;
    let vram_byte_size = efi_graphics_output_protocol.mode.frame_buffer_size;

    // VRAM領域を、1ピクセル=u32のスライスとしてRustから扱えるようにする
    // SAFETY: GOPが返すアドレス/サイズが有効かつ他から参照されていないことを前提とする
    let vram = unsafe {
        slice::from_raw_parts_mut(vram_addr as *mut u32, vram_byte_size / size_of::<u32>())
    };
    // NOTE: u32を0x00RRGGBBとして書き込む(リトルエンディアンなのでメモリ上はB,G,R,予約の順)。(今は_skipとしているが)mode.info.pixel_formatで確認可能
    for e in vram {
        *e = 0x00ffffff;
    }
    loop {
        // 割り込みがあるまで停止
        unsafe { asm!("hlt") }
    }
}

/// UEFIのBoot Service Table
///
/// ファームウェアが提供する関数ポインタ群。
/// rustではコンパイラがメモリ上でのフィールドの並び順を自由に変えてしまうので、
/// UEFIの仕様で固定されているべきの並び順が変わってしまう可能性がある。
/// そのため`#[repr(C)]`が必要
#[repr(C)]
struct EfiBootServicesTable {
    /// `EFI_TABLE_HEADER`(24byte) + いろいろな関数ポインタ(37 x 8byte)
    /// 今使いたいのは`locate_protocol`だけなのでskip
    _skip: [u8; 320],
    /// GUIDを指定してプロトコルを検索し、ポインタを受け取る
    locate_protocol: extern "efiapi" fn(
        protocol: *const EfiGuid,
        registration: *const EfiVoid,
        interface: *mut *mut EfiVoid,
    ) -> EfiStatus,
}

/// `locate_protocol`が仕様通り320 byte目に来ていることの検証
/// ズレると別の関数が呼ばれて不定な動作となる
const _: () = assert!(offset_of!(EfiBootServicesTable, locate_protocol) == 320);

/// UEFIのSystem Table。ファームウェアが`efi_main`の引数として渡してくれる
///
/// ここからBoot Services Tableを受け取り、各種protocolへ到達する
#[repr(C)]
struct EfiSystemTable {
    /// `EFI_TABLE_HEADER`(24byte) + いろいろ(9 x 8byte)読み飛ばす
    /// FirmwareVender,FirmwareRevision,Console関連のhandle/Protocol Pointer,RuntimeServices(計72byte)
    _skip: [u8; 96],
    /// EFI Boot Services Tableへの参照
    pub boot_services: &'static EfiBootServicesTable,
}

/// `boot_services`が仕様通り320 byte目に来ていることの検証
/// ズレると別のポインタをBoot Services Tableとして参照してしまう
const _: () = assert!(offset_of!(EfiSystemTable, boot_services) == 96);

/// Graphics Output Protocol のGUID。
///
/// 正規表記は `9042a9de-23dc-4a38-96fb-7aded080516a`。
/// 参考: https://uefi.org/specs/UEFI/2.10/12_Protocols_Console_Support.html#efi-graphics-output-protocol
const EFI_GRAPHICS_OUTPUT_PROTOCOL_GUID: EfiGuid = EfiGuid {
    data0: 0x9042a9de,
    data1: 0x23dc,
    data2: 0x4a38,
    data3: [0x96, 0xfb, 0x7a, 0xde, 0xd0, 0x80, 0x51, 0x6a],
};

/// UEFI仕様のGUID表現（`EFI_GUID`）。
///
/// 前半3フィールドは整数としてリトルエンディアンで格納される
/// `data3` だけは書かれた順のままバイト列として並ぶ
/// メモリ上のfieldの場所が変わらないように#[repr(C)]とする
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct EfiGuid {
    pub data0: u32,
    pub data1: u16,
    pub data2: u16,
    pub data3: [u8; 8],
}
const _: () = assert!(size_of::<EfiGuid>() == 16);

/// EFI GOP
///
/// 参考: https://uefi.org/specs/UEFI/2.10/12_Protocols_Console_Support.html#:~:text=EFI_GRAPHICS_OUTPUT_PROTOCOL;
#[repr(C)]
#[derive(Debug)]
struct EfiGraphicsOutputProtocol<'a> {
    _skip: [u64; 3],
    pub mode: &'a EfiGraphicsOutputProtocolMode<'a>,
}
const _: () = assert!(offset_of!(EfiGraphicsOutputProtocol, mode) == 24);
const _: () = assert!(size_of::<EfiGraphicsOutputProtocol>() == 32);

/// GOPの現在のMode情報
///
/// メモリ上のfieldの場所が変わらないように#[repr(C)]とする
/// EFI_PHYSICAL_ADDRESS は u64 らしい
/// usizeは64bit環境ならu64=8byte
/// 参考: https://uefi.org/specs/UEFI/2.10/12_Protocols_Console_Support.html#:~:text=EFI_GRAPHICS_OUTPUT_PROTOCOL_MODE;
#[repr(C)]
#[derive(Debug)]
struct EfiGraphicsOutputProtocolMode<'a> {
    pub max_mode: u32,
    pub mode: u32,
    pub info: &'a EfiGraphicsOutputModeInformation,
    pub size_of_info: usize,
    /// frame_buffer=画面に表示される各pixelの情報。そのメモリ領域の開始アドレス
    pub frame_buffer_base: u64,
    pub frame_buffer_size: usize,
}
const _: () = assert!(size_of::<EfiGraphicsOutputProtocolMode>() == 40);

/// EFI Graphic ProtocolのGraphics Modeの情報
///
/// 参考: https://uefi.org/specs/UEFI/2.10/12_Protocols_Console_Support.html#:~:text=EFI_GRAPHICS_OUTPUT_MODE_INFORMATION;
#[repr(C)]
#[derive(Debug)]
struct EfiGraphicsOutputModeInformation {
    version: u32,
    /// 水平方向の画素数
    pub horizontal_resolution: u32,
    /// 垂直方向の画素数
    pub vertical_resolution: u32,
    _padding0: [u8; 20],
    /// 水平方向のデータに含まれる画素数
    /// (例)64byte分を一回で転送するCPUだと、1366x768のディスプレイでは1366ではなく1376転送したい
    /// そういう場合に、h_resは1366だがこっちは1376となったりする。pixel座標の計算はこちらを使用する
    pub pixels_per_scan_line: u32,
}
const _: () = assert!(size_of::<EfiGraphicsOutputModeInformation>() == 36);

/// UEFIからEfiGOPを取得
fn locate_graphic_protocol<'a>(
    efi_system_table: &EfiSystemTable,
) -> Result<&'a EfiGraphicsOutputProtocol<'a>> {
    let mut graphic_output_protocol = null_mut::<EfiGraphicsOutputProtocol>();
    let status = (efi_system_table.boot_services.locate_protocol)(
        &EFI_GRAPHICS_OUTPUT_PROTOCOL_GUID,
        null_mut::<EfiVoid>(),
        &mut graphic_output_protocol as *mut *mut EfiGraphicsOutputProtocol as *mut *mut EfiVoid,
    );
    if status != EfiStatus::Success {
        return Err("Failed to locate graphics output protocol");
    }
    Ok(unsafe { &*graphic_output_protocol })
}

/// パニック時の停止処理
///
/// `no_std` ではパニック時の挙動を自前で定義する必要がある。testビルドでは
/// std側の実装と衝突するため `cfg(not(test))` で除外している。
#[cfg(not(test))]
#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        // 割り込みがあるまで停止
        unsafe { asm!("hlt") }
    }
}
