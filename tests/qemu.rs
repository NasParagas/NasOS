//! QEMU上で実行される統合テスト
//!
//! `Cargo.toml`で`harness = false`にしてあるため、このファイルは`--test`なしの
//! ただのバイナリとしてビルドされる。つまり標準のテストハーネスは存在せず、
//! `#[test]`も収集されないので、entry pointもテストの呼び出しも自分で書く。
//!
//! 実行:
//!   just test
//!
//! QEMUへ実行を委ねるrunnerの指定をjustfileの環境変数で渡しているため、
//! `cargo test`を直接叩くとホストで.efiを実行しようとして失敗する。
//!
//! 流れ:
//!   cargo が このファイルを .efi にビルド
//!     -> scripts/qemu-runner.sh に渡す
//!       -> QEMUが起動し、下の efi_main が走る
//!         -> 結果をシリアルに出しつつ exit_qemu で終了コードを返す

#![no_std]
#![no_main]

use core::fmt::Write as _;
use core::mem::size_of;
use core::panic::PanicInfo;

use nas::font::{FONT, FONT_HEIGHT, FONT_WIDTH, hex_digit};
use nas::graphics::{Bitmap, DisplayWriter, VramBufferInfo};
use nas::qemu::{QemuExitCode, exit_qemu};
use nas::serial::Serial;
use nas::uefi::{
    EfiHandle, EfiMemoryDescriptor, EfiMemoryType, EfiStatus, EfiSystemTable, MemoryMapHolder,
    locate_graphic_protocol,
};
use nas::{serial_print, serial_println};

/// テスト関数を順に呼び、名前と結果をシリアルに出す
///
/// `custom_test_frameworks`(nightly)が自動でやってくれる収集を手でやる部分。
/// 失敗した場合はassertがpanicし、下のpanic_handlerがQEMUごと落とすので、
/// ここに失敗時の分岐は要らない
macro_rules! run_tests {
    ($system_table:expr, $($name:ident),* $(,)?) => {{
        let mut passed = 0;
        $(
            serial_print!("test {} ... ", stringify!($name));
            $name($system_table);
            serial_println!("ok");
            passed += 1;
        )*
        passed
    }};
}

#[unsafe(no_mangle)]
extern "efiapi" fn efi_main(_image_handle: EfiHandle, efi_system_table: &EfiSystemTable) {
    Serial::init();
    serial_println!();
    serial_println!("running tests");

    // 全テストの引数を`&EfiSystemTable`で揃えて、マクロ側を単純にしている。
    // UEFIを使わないテストは`_`で受け流す
    let passed = run_tests![
        efi_system_table,
        hex_digit_parses_all_notations,
        font_glyph_bit_order_is_msb_left,
        font_space_glyph_is_blank,
        pixel_at_mut_rejects_out_of_range,
        pixel_at_mut_writes_to_expected_offset,
        display_writer_wraps_on_newline,
        memory_map_reports_conventional_memory,
        gop_reports_usable_resolution,
    ];

    serial_println!();
    serial_println!("test result: ok. {} passed", passed);
    exit_qemu(QemuExitCode::Success)
}

/// テスト失敗の受け口
///
/// `assert!`が失敗するとpanicし、ここへ来る。失敗内容をシリアルに出してから
/// QEMUを失敗の終了コードで終わらせると、runnerがcargoに非0を返す
#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    serial_println!("FAILED");
    serial_println!("{}", info);
    exit_qemu(QemuExitCode::Failed)
}

/// テスト用に、渡したスライスをフレームバッファに見立てた`VramBufferInfo`を作る
fn test_bitmap(buf: &mut [u32], width: i64, height: i64) -> VramBufferInfo {
    assert!(buf.len() as i64 >= width * height, "bufが足りない");
    VramBufferInfo {
        // 生ポインタにした時点でbufの借用は切れるので、呼び出し側でbufを読み直せる
        buf: buf.as_mut_ptr() as *mut u8,
        width,
        height,
        pixels_per_line: width,
    }
}

fn hex_digit_parses_all_notations(_: &EfiSystemTable) {
    assert_eq!(hex_digit(b'0'), 0);
    assert_eq!(hex_digit(b'9'), 9);
    assert_eq!(hex_digit(b'a'), 10);
    assert_eq!(hex_digit(b'f'), 15);
    // 大文字と小文字は同じ値になる
    assert_eq!(hex_digit(b'A'), 10);
    assert_eq!(hex_digit(b'F'), 15);
}

/// `parse_font`が最上位bitを左端のドットに割り当てていることの確認
///
/// ここが逆になると、文字が左右反転して表示される
fn font_glyph_bit_order_is_msb_left(_: &EfiSystemTable) {
    let a = &FONT[b'A' as usize];
    // font.txt の 0x41 は以下の並びになっている
    //   row0  ........
    //   row1  ...**...
    //   row9  .******.
    //   row13 ***..***
    assert_eq!(a[0], 0b0000_0000);
    assert_eq!(a[1], 0b0001_1000);
    assert_eq!(a[9], 0b0111_1110);
    assert_eq!(a[13], 0b1110_0111);
}

fn font_space_glyph_is_blank(_: &EfiSystemTable) {
    assert_eq!(FONT[b' ' as usize], [0u8; FONT_HEIGHT as usize]);
}

fn pixel_at_mut_rejects_out_of_range(_: &EfiSystemTable) {
    let mut buf = [0u32; 32];
    let mut vram = test_bitmap(&mut buf, 8, 4);

    // 四隅は有効
    assert!(vram.pixel_at_mut(0, 0).is_some());
    assert!(vram.pixel_at_mut(7, 3).is_some());
    // 1つでもはみ出したらNone。画面外へ描こうとしても壊れないことを保証している
    assert!(vram.pixel_at_mut(-1, 0).is_none());
    assert!(vram.pixel_at_mut(0, -1).is_none());
    assert!(vram.pixel_at_mut(8, 0).is_none());
    assert!(vram.pixel_at_mut(0, 4).is_none());
}

fn pixel_at_mut_writes_to_expected_offset(_: &EfiSystemTable) {
    let mut buf = [0u32; 32];
    let mut vram = test_bitmap(&mut buf, 8, 4);

    *vram.pixel_at_mut(2, 1).unwrap() = 0x00abcdef;

    // (x, y)は `y * pixels_per_line + x` 番目の要素に対応する
    assert_eq!(buf[1 * 8 + 2], 0x00abcdef);
    // 他の場所を巻き込んでいないこと
    assert_eq!(buf[0], 0);
}

/// `\n`で次の行の先頭に戻ることの確認
fn display_writer_wraps_on_newline(_: &EfiSystemTable) {
    // 8x16の文字セルが縦に2つ入るだけの大きさ
    const W: i64 = FONT_WIDTH;
    const H: i64 = FONT_HEIGHT * 2;
    let mut buf = [0u32; (W * H) as usize];
    let mut vram = test_bitmap(&mut buf, W, H);

    let _ = write!(DisplayWriter::new(&mut vram, 0, 0, 0x00ffffff), "A\nA");

    let has_lit_pixel = |from: i64, to: i64| -> bool {
        for y in from..to {
            for x in 0..W {
                if buf[(y * W + x) as usize] != 0 {
                    return true;
                }
            }
        }
        false
    };
    assert!(has_lit_pixel(0, FONT_HEIGHT), "1行目に何も描かれていない");
    assert!(
        has_lit_pixel(FONT_HEIGHT, H),
        "改行後の2行目に何も描かれていない"
    );
}

fn memory_map_reports_conventional_memory(system_table: &EfiSystemTable) {
    let mut map = MemoryMapHolder::new();
    assert_eq!(
        system_table.boot_services.get_memory_map(&mut map),
        EfiStatus::Success
    );
    // iterはこの値ぶんずつ進むので、0のままだと無限ループになる
    assert!(map.descriptor_size() >= size_of::<EfiMemoryDescriptor>());

    let pages: u64 = map
        .iter()
        .filter(|e| e.memory_type == EfiMemoryType::EfiConventionalMemory)
        .map(|e| e.number_of_pages)
        .sum();
    // runnerは-m 4Gで起動しているが、その値を変えても壊れないよう緩く見る
    assert!(
        pages * 4096 > 64 * 1024 * 1024,
        "使用可能メモリが少なすぎる"
    );
}

fn gop_reports_usable_resolution(system_table: &EfiSystemTable) {
    let gop = locate_graphic_protocol(system_table).expect("GOPを取得できなかった");
    let info = gop.mode.info;

    assert!(info.horizontal_resolution > 0);
    assert!(info.vertical_resolution > 0);
    // 1行あたりの転送画素数は、実際の横解像度以上でなければならない
    assert!(info.pixels_per_scan_line >= info.horizontal_resolution);
    assert!(gop.mode.frame_buffer_base != 0);
}
