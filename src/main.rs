#![no_std]
#![no_main]

use core::arch::asm;
use core::fmt::Write;
use core::panic::PanicInfo;

use nas::graphics::{Bitmap, DisplayWriter, VramBufferInfo};
use nas::uefi::{
    EfiHandle, EfiMemoryType, EfiStatus, EfiSystemTable, MemoryMapHolder, Result,
    locate_graphic_protocol,
};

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

/// GOPから受け取ったフレームバッファの情報を、描画側の`VramBufferInfo`に詰め替える
fn init_display(efi_system_table: &EfiSystemTable) -> Result<VramBufferInfo> {
    let graphic_protocol = locate_graphic_protocol(efi_system_table)?;
    Ok(VramBufferInfo {
        buf: graphic_protocol.mode.frame_buffer_base as *mut u8,
        width: graphic_protocol.mode.info.horizontal_resolution as i64,
        height: graphic_protocol.mode.info.vertical_resolution as i64,
        pixels_per_line: graphic_protocol.mode.info.pixels_per_scan_line as i64,
    })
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
