//! UEFI仕様の型・構造体・プロトコル
//!
//! ファームウェアとのABIそのものなので、構造体の並び順やサイズは仕様で固定されている。
//! `#[repr(C)]`と`offset_of!`によるコンパイル時アサートで、それを崩さないようにしている

use core::mem::offset_of;
use core::mem::size_of;
use core::ptr::null_mut;

/// UEFI仕様のvoid*
/// C のvoid *は、「型は不明だがとりあえずメモリ上のどこかを指すアドレス」を表すポインタ
/// どのプロトコルが返るかはGUID次第なので、型を固定して書けない
pub type EfiVoid = u8;
/// typedef VOID *EFI_HANDLE;
/// claude: ファームウェアが内部で管理しているオブジェクト(ロード済みイメージ、デバイス、プロトコルの実体など)を表す不透明な識別子
/// claude: 中身を見ることは想定されてない
pub type EfiHandle = usize;
/// claude: no_stdでallocatorがないため、ヒープを使用するstringは使えない。ので、'staticとしてライフタイムをプログラム終了時までとしてヒープなしで文字列を使用している
pub type Result<T> = core::result::Result<T, &'static str>;

/// 結果を変数に束縛しなかった場合、警告が出るようにmust_useをつけている
#[derive(Debug, PartialEq, Eq, Copy, Clone)]
#[must_use]
#[repr(u64)]
pub enum EfiStatus {
    Success = 0,
}

/// UEFIのBoot Service Table
///
/// ファームウェアが提供する関数ポインタ群。
/// rustではコンパイラがメモリ上でのフィールドの並び順を自由に変えてしまうので、
/// UEFIの仕様で固定されているべきの並び順が変わってしまう可能性がある。
/// そのため`#[repr(C)]`が必要
/// 参考: https://uefi.org/specs/UEFI/2.10/04_EFI_System_Table.html#efi-boot-services-table
/// extern "efiapi"については⇩を参考
/// https://doc.rust-lang.org/rustc/platform-support/unknown-uefi.html#:~:text=The%20special%20efiapi,targets%20at%20least).
#[repr(C)]
pub struct EfiBootServicesTable {
    /// `EFI_TABLE_HEADER`(24byte) + いろいろな関数ポインタ(4 x 8byte)
    /// 今使いたいのは`locate_protocol`だけなのでskip
    _skip0: [u8; 56],
    /// 参考: https://uefi.org/specs/UEFI/2.10/07_Services_Boot_Services.html#efi-boot-services-getmemorymap
    /// memory map は 以下の構造体の配列として返却される
    /// typedef struct {
    ///     UINT32                     Type;
    ///     EFI_PHYSICAL_ADDRESS       PhysicalStart;
    ///     EFI_VIRTUAL_ADDRESS        VirtualStart;
    ///     UINT64                     NumberOfPages;
    ///     UINT64                     Attribute;
    /// } EFI_MEMORY_DESCRIPTOR;
    /// その memory region がどのような用途なのか、が Type に格納されている
    /// memory map =
    /// このマシンの物理/仮想メモリのどこが何に使われていて、どこを使って良いのか
    /// の一覧表
    get_memory_map: extern "efiapi" fn(
        memory_map_size: *mut usize,
        // ファームウェアが現在の memory map を配置するbufferへのpointer
        memory_map: *mut u8,
        // TODO:
        // 仕様書からは、memory_mapはEFI_MEMORY_DESCRIPTORを返すはずだが、uint8で良い理由がわからない...
        map_key: *mut usize,
        descriptor_size: *mut usize,
        descriptor_version: *mut u32,
    ) -> EfiStatus,

    _skip1: [u8; 168],

    /// UEFI の BootServices とお別れする
    ///
    /// 参考: https://uefi.org/specs/UEFI/2.11/07_Services_Boot_Services.html#efi-boot-services-exitbootservices
    pub exit_boot_services:
        extern "efiapi" fn(image_handle: EfiHandle, map_key: usize) -> EfiStatus,

    _skip2: [u8; 80],

    /// GUIDを指定してプロトコルを検索し、ポインタを受け取る
    locate_protocol: extern "efiapi" fn(
        protocol: *const EfiGuid,
        registration: *const EfiVoid,
        interface: *mut *mut EfiVoid,
    ) -> EfiStatus,
}

impl EfiBootServicesTable {
    pub fn get_memory_map(&self, map: &mut MemoryMapHolder) -> EfiStatus {
        (self.get_memory_map)(
            &mut map.memory_map_size,
            map.memory_map_buffer.as_mut_ptr(),
            &mut map.map_key,
            &mut map.descriptor_size,
            &mut map.descriptor_version,
        )
    }
}

const _: () = assert!(offset_of!(EfiBootServicesTable, get_memory_map) == 56);
const _: () = assert!(offset_of!(EfiBootServicesTable, exit_boot_services) == 232);
const _: () = assert!(offset_of!(EfiBootServicesTable, locate_protocol) == 320);

/// UEFIの`get_memory_map`は、あるメモリ領域の descriptor の配列を返す
/// 参考: https://uefi.org/specs/UEFI/2.10/07_Services_Boot_Services.html#:~:text=EFI_MEMORY_DESCRIPTOR;
/// TODO: それぞれの引数の型がなぜそれで良いのかあまり分かってない
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct EfiMemoryDescriptor {
    pub memory_type: EfiMemoryType,
    pub physical_start: u64,
    pub virtual_start: u64,
    pub number_of_pages: u64,
    pub attribute: u64,
}

/// UEFIの`get_memory_map`によって返却されるメモリ領域の descriptor が示すメモリ領域の種類
/// 参考: https://uefi.org/specs/UEFI/2.10/07_Services_Boot_Services.html#efi-boot-services-allocatepages
#[repr(i64)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EfiMemoryType {
    EfiReservedMemoryType = 0,
    EfiLoaderCode,
    EfiLoaderData,
    EfiBootServicesCode,
    EfiBootServicesData,
    EfiRuntimeServicesCode,
    EfiRuntimeServicesData,
    EfiConventionalMemory,
    EfiUnusableMemory,
    EfiACPIReclaimMemory,
    EfiACPIMemoryNVS,
    EfiMemoryMappedIO,
    EfiMemoryMappedIOPortSpace,
    EfiPalCode,
    EfiPersistentMemory,
    EfiUnacceptedMemoryType,
    EfiMaxMemoryType,
}

const MEMORY_MAP_BUFFER_SIZE: usize = 0x8000;

pub struct MemoryMapHolder {
    memory_map_buffer: [u8; MEMORY_MAP_BUFFER_SIZE],
    memory_map_size: usize,
    pub map_key: usize,
    descriptor_size: usize,
    descriptor_version: u32,
}

pub struct MemoryMapIterator<'a> {
    map: &'a MemoryMapHolder,
    offset: usize,
}

impl<'a> Iterator for MemoryMapIterator<'a> {
    type Item = &'a EfiMemoryDescriptor;
    fn next(&mut self) -> Option<&'a EfiMemoryDescriptor> {
        if self.offset >= self.map.memory_map_size {
            None
        } else {
            let e: &EfiMemoryDescriptor = unsafe {
                &*(self.map.memory_map_buffer.as_ptr().add(self.offset)
                    as *const EfiMemoryDescriptor)
            };
            self.offset += self.map.descriptor_size;
            Some(e)
        }
    }
}

impl MemoryMapHolder {
    /// MemoryMapHolder の初期化
    pub const fn new() -> MemoryMapHolder {
        MemoryMapHolder {
            memory_map_buffer: [0; MEMORY_MAP_BUFFER_SIZE],
            memory_map_size: MEMORY_MAP_BUFFER_SIZE,
            map_key: 0,
            descriptor_size: 0,
            descriptor_version: 0,
        }
    }

    pub fn iter(&self) -> MemoryMapIterator<'_> {
        MemoryMapIterator {
            map: self,
            offset: 0,
        }
    }

    /// ファームウェアが申告した descriptor 1個ぶんのサイズ
    ///
    /// `iter`はこの値ぶんずつ進むので、0だと無限ループになる。
    /// テストから健全性を確認できるように公開している
    pub fn descriptor_size(&self) -> usize {
        self.descriptor_size
    }
}

/// UEFIのSystem Table。ファームウェアが`efi_main`の引数として渡してくれる
///
/// ここからBoot Services Tableを受け取り、各種protocolへ到達する
/// 参考: https://uefi.org/specs/UEFI/2.10/04_EFI_System_Table.html#efi-system-table-1
#[repr(C)]
pub struct EfiSystemTable {
    /// `EFI_TABLE_HEADER`(24byte) + いろいろ(9 x 8byte)読み飛ばす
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
pub struct EfiGuid {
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
pub struct EfiGraphicsOutputProtocol<'a> {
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
pub struct EfiGraphicsOutputProtocolMode<'a> {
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
pub struct EfiGraphicsOutputModeInformation {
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
pub fn locate_graphic_protocol<'a>(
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
