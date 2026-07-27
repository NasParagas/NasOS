#![no_std]
#![no_main]

use core::arch::asm;
use core::cmp::min;
use core::fmt::Write;
use core::mem::offset_of;
use core::mem::size_of;
use core::panic::PanicInfo;
use core::ptr::null_mut;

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
/// `x86_64-unknown-uefi`をtargetとすると、rustcがリンカに対して(デフォルトでは)`/entry:efi_main`を渡すため、この名前のシンボルがPE headerのエントリポイントとして書き込まれる
/// symbol maglingによって関数名が修飾されるとシンボル名が修飾されてエントリポイントとしての判定に影響が出るため、`no_mangle`として修飾されないようにしている
/// 参考:
/// https://doc.rust-lang.org/rustc/platform-support/unknown-uefi.html#:~:text=Similarly%2C%20the%20entry,set%20to%20abort%2C
/// https://doc.rust-lang.org/stable/rustc/symbol-mangling/index.html
#[unsafe(no_mangle)]
extern "efiapi" fn efi_main(image_handle: EfiHandle, efi_system_table: &EfiSystemTable) {
    const BACKGROUND_COLOR: u32 = 0x8c7db3;
    const FOREGROUND_COLOR: u32 = 0x000000;
    // frame buffer を初期化
    let mut display = init_display(efi_system_table).expect("Failed to initialize vram");
    for y in 0..display.height {
        for x in 0..display.width {
            if let Some(pixel) = display.pixel_at_mut(x, y) {
                *pixel = BACKGROUND_COLOR;
            }
        }
    }
    let mut writer = DisplayWriter::new(&mut display, 32, 32, FOREGROUND_COLOR);
    let _ = writeln!(writer, "Hello!");
    let _ = writeln!(writer, "Nas booted.");

    // UEFI から取得した memory map を保持する予定の変数
    let mut memory_map = MemoryMapHolder::new();
    let status = efi_system_table
        .boot_services
        .get_memory_map(&mut memory_map);
    let mut total_pages: u64 = 0;
    if status == EfiStatus::Success {
        let _ = writeln!(writer, "Get memory map.");
        // writerがカーソルを保持しているので、writeln!のたびに次の行へ進む
        for e in memory_map.iter() {
            // CONVENTIONAL_MEMORY が通常の DRAM として使える領域なので、これのみ表示
            if e.memory_type != EfiMemoryType::EfiConventionalMemory {
                continue;
            }
            // UEFIのpage sizeは常に4KiB。壊れたdescriptorが来てもpanicしないよう
            // saturating演算にしておく(この時点ではpanicしても何も表示できない)
            let bytes = e.number_of_pages.saturating_mul(4096);
            let end = e.physical_start.saturating_add(bytes);
            // 画面外へはみ出した行はpixel_at_mutが捨てるので、何も起きない
            let _ = writeln!(
                writer,
                "{:#018x}-{:#018x} {:?}",
                e.physical_start, end, e.memory_type
            );
            total_pages = memory_map
                .iter()
                .filter(|e| e.memory_type == EfiMemoryType::EfiConventionalMemory)
                .map(|e| e.number_of_pages)
                .sum();
        }
    } else {
        let _ = writeln!(writer, "Failed to get memory map.");
    }
    let _ = writeln!(
        writer,
        "Available memory: {} MiB ({} pages)",
        total_pages * 4096 / 1024 / 1024,
        total_pages
    );

    exit_from_efi_boot_services(image_handle, efi_system_table, &mut memory_map);

    writeln!(writer, "Hello Non-UEFI world!").unwrap();

    loop {
        // 割り込みがあるまで停止
        unsafe { asm!("hlt") }
    }
}

fn exit_from_efi_boot_services(
    image_handle: EfiHandle,
    efi_system_table: &EfiSystemTable,
    memory_map: &mut MemoryMapHolder,
) {
    loop {
        let status = efi_system_table.boot_services.get_memory_map(memory_map);
        assert_eq!(status, EfiStatus::Success);
        let status =
            (efi_system_table.boot_services.exit_boot_services)(image_handle, memory_map.map_key);
        if status == EfiStatus::Success {
            break;
        }
    }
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

/// 2次元の画像を抽象化したインターフェース
trait Bitmap {
    fn bytes_per_pixel(&self) -> i64;
    fn pixels_per_line(&self) -> i64;
    fn width(&self) -> i64;
    fn height(&self) -> i64;
    fn buf_mut(&mut self) -> *mut u8;
    fn unchecked_pixel_at_mut(&mut self, x: i64, y: i64) -> *mut u32 {
        // SAFETY: 座標が有効である限りは返却されるpointerも有効
        unsafe {
            self.buf_mut()
                .add(((y * self.pixels_per_line() + x) * self.bytes_per_pixel()) as usize)
                as *mut u32
        }
    }
    fn pixel_at_mut(&mut self, x: i64, y: i64) -> Option<&mut u32> {
        if self.is_in_x_range(x) && self.is_in_y_range(y) {
            // SAFETY: 上記のチェックが通れば(x,y)はいつでも有効
            unsafe { Some(&mut *(self.unchecked_pixel_at_mut(x, y))) }
        } else {
            None
        }
    }
    fn is_in_x_range(&self, px: i64) -> bool {
        0 <= px && px < min(self.width(), self.pixels_per_line())
    }
    fn is_in_y_range(&self, py: i64) -> bool {
        0 <= py && py < self.height()
    }
}

impl Bitmap for VramBufferInfo {
    fn bytes_per_pixel(&self) -> i64 {
        4
    }
    fn pixels_per_line(&self) -> i64 {
        self.pixels_per_line
    }
    fn width(&self) -> i64 {
        self.width
    }
    fn height(&self) -> i64 {
        self.height
    }
    fn buf_mut(&mut self) -> *mut u8 {
        self.buf
    }
}

#[derive(Clone, Copy)]
struct VramBufferInfo {
    buf: *mut u8,
    width: i64,
    height: i64,
    pixels_per_line: i64,
}

fn init_display(efi_system_table: &EfiSystemTable) -> Result<VramBufferInfo> {
    let graphic_protocol = locate_graphic_protocol(efi_system_table)?;
    Ok(VramBufferInfo {
        buf: graphic_protocol.mode.frame_buffer_base as *mut u8,
        width: graphic_protocol.mode.info.horizontal_resolution as i64,
        height: graphic_protocol.mode.info.vertical_resolution as i64,
        pixels_per_line: graphic_protocol.mode.info.pixels_per_scan_line as i64,
    })
}

/// フォント1文字ぶんのセルの大きさ(px)
const FONT_WIDTH: i64 = 8;
const FONT_HEIGHT: i64 = 16;

/// `font.txt`をコンパイル時に解釈したビットマップフォント
///
/// `FONT[文字コード][行]`が、その行8ドットぶんのビットマスク。最上位bitが左端のドットに対応する。
/// 256文字 x 16byte = 4KBがそのままバイナリのread only領域に載る
static FONT: [[u8; FONT_HEIGHT as usize]; 256] = parse_font(include_str!("../font.txt"));

/// `font.txt`を解釈して、1行=1byteのビットマスクに変換する
///
/// 想定する形式:
///   `0xNN`       これ以降が文字コードNNのグリフであることを示す
///   `.`と`*`の行  グリフの1行。`*`が点灯するドット
///   空行          読み飛ばす(グリフ間の区切りに使われているが、行数は揃っていない)
///
/// `const fn`なのでコンパイル時に評価され、実行時のパースコストはゼロ。
/// データが壊れていればコンパイルエラーになる。
/// なお`font.txt`には9文字ある行が存在する可能性があるため、9文字目以降は読み捨てている
const fn parse_font(src: &str) -> [[u8; FONT_HEIGHT as usize]; 256] {
    let src = src.as_bytes();
    let mut font = [[0u8; FONT_HEIGHT as usize]; 256];
    // 今読んでいるグリフの文字コードと、その何行目か
    let mut code = 0;
    let mut row = 0;
    let mut i = 0;
    while i < src.len() {
        // 改行までを1行として切り出す
        let mut end = i;
        while end < src.len() && src[end] != b'\n' {
            end += 1;
        }
        let len = end - i;
        if len == 0 {
            // 空行なので何もしない
        } else if src[i] == b'0' && len >= 4 && src[i + 1] == b'x' {
            code = hex_digit(src[i + 2]) * 16 + hex_digit(src[i + 3]);
            row = 0;
        } else {
            assert!(len >= FONT_WIDTH as usize, "グリフの行が8文字に満たない");
            assert!(row < FONT_HEIGHT as usize, "1つのグリフが16行を超えている");
            let mut bits = 0u8;
            let mut dx = 0;
            while dx < FONT_WIDTH as usize {
                if src[i + dx] == b'*' {
                    // 左端のドットを最上位bitに置く
                    bits |= 1 << (FONT_WIDTH as usize - 1 - dx);
                }
                dx += 1;
            }
            font[code][row] = bits;
            row += 1;
        }
        i = end + 1;
    }
    font
}

/// 16進数1桁を数値に変換する
const fn hex_digit(c: u8) -> usize {
    match c {
        b'0'..=b'9' => (c - b'0') as usize,
        b'a'..=b'f' => (c - b'a' + 10) as usize,
        b'A'..=b'F' => (c - b'A' + 10) as usize,
        _ => panic!("フォント定義に16進数でない文字がある"),
    }
}

/// 文字コードを指定してグリフを1つ描画する
///
/// `(x, y)`は8*16の文字セルの左上のpixel座標。
/// 画面外へはみ出したドットは`pixel_at_mut`が`None`を返すので黙って捨てられる
fn draw_font_glyph<T: Bitmap>(buf: &mut T, x: i64, y: i64, color: u32, code: u8) {
    let glyph = &FONT[code as usize];
    for dy in 0..FONT_HEIGHT {
        let bits = glyph[dy as usize];
        for dx in 0..FONT_WIDTH {
            // 最上位bitが左端なので、左から順に見るには上位bitから取り出す
            if (bits >> (FONT_WIDTH - 1 - dx)) & 1 == 0 {
                continue;
            }
            if let Some(pixel) = buf.pixel_at_mut(x + dx, y + dy) {
                *pixel = color;
            }
        }
    }
}

/// 1文字を描画する
///
/// `font.txt`の0x80以降はCP437と半角カナが混在した並びでUnicodeと対応しないため、
/// ASCII以外は`?`で代替する
fn draw_char<T: Bitmap>(buf: &mut T, x: i64, y: i64, color: u32, c: char) {
    let code = if c.is_ascii() { c as u8 } else { b'?' };
    draw_font_glyph(buf, x, y, color, code);
}

/// 文字列を描画する
///
/// `(x, y)`は1文字目の文字セルの左上のpixel座標。
/// `\n`があれば、最初に指定したxまで戻って1行ぶん下に下がる
fn draw_str<T: Bitmap>(buf: &mut T, x: i64, y: i64, color: u32, s: &str) {
    // 書き込み位置を進める処理はDisplayWriterと同じなので、そちらに任せる
    let _ = DisplayWriter::new(buf, x, y, color).write_str(s);
}

/// カーソルを保持して、続きから文字を書いていくためのwriter
///
/// `core::fmt::Write`を実装しているので`write!`/`writeln!`マクロが使える。
/// `no_std`にはヒープが無く`format!`(結果を`String`で返す)が使えないため、
/// 「フォーマット結果を1文字ずつ受け取って、その場で描画する」この形を取る。
/// バッファもアロケータも要らない
struct DisplayWriter<'a, T: Bitmap> {
    buf: &'a mut T,
    color: u32,
    /// 改行したときに戻るx座標
    left: i64,
    /// 次の1文字を書くセルの左上のpixel座標
    x: i64,
    y: i64,
}

impl<'a, T: Bitmap> DisplayWriter<'a, T> {
    /// `(x, y)`は1文字目の文字セルの左上のpixel座標
    fn new(buf: &'a mut T, x: i64, y: i64, color: u32) -> Self {
        Self {
            buf,
            color,
            left: x,
            x,
            y,
        }
    }
}

impl<T: Bitmap> Write for DisplayWriter<'_, T> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for c in s.chars() {
            if c == '\n' {
                self.x = self.left;
                self.y += FONT_HEIGHT;
                continue;
            }
            draw_char(self.buf, self.x, self.y, self.color, c);
            self.x += FONT_WIDTH;
        }
        // 画面外への書き込みはpixel_at_mutが捨てるので、失敗することはない
        Ok(())
    }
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
struct EfiBootServicesTable {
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
    exit_boot_services: extern "efiapi" fn(image_handle: EfiHandle, map_key: usize) -> EfiStatus,

    _skip2: [u8; 80],

    /// GUIDを指定してプロトコルを検索し、ポインタを受け取る
    locate_protocol: extern "efiapi" fn(
        protocol: *const EfiGuid,
        registration: *const EfiVoid,
        interface: *mut *mut EfiVoid,
    ) -> EfiStatus,
}

impl EfiBootServicesTable {
    fn get_memory_map(&self, map: &mut MemoryMapHolder) -> EfiStatus {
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
struct EfiMemoryDescriptor {
    memory_type: EfiMemoryType,
    physical_start: u64,
    virtual_start: u64,
    number_of_pages: u64,
    attribute: u64,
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

struct MemoryMapHolder {
    memory_map_buffer: [u8; MEMORY_MAP_BUFFER_SIZE],
    memory_map_size: usize,
    map_key: usize,
    descriptor_size: usize,
    descriptor_version: u32,
}

struct MemoryMapIterator<'a> {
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

    pub fn iter(&self) -> MemoryMapIterator {
        MemoryMapIterator {
            map: self,
            offset: 0,
        }
    }
}

/// UEFIのSystem Table。ファームウェアが`efi_main`の引数として渡してくれる
///
/// ここからBoot Services Tableを受け取り、各種protocolへ到達する
/// 参考: https://uefi.org/specs/UEFI/2.10/04_EFI_System_Table.html#efi-system-table-1
#[repr(C)]
struct EfiSystemTable {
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
