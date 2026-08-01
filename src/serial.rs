//! シリアルポート(COM1)への出力
//!
//! QEMUを`-serial stdio`で起動すると、ここに書いた文字がそのままホストの端末に出る。
//! 画面(GOP)と違ってExitBootServicesの後でも使えるし、ホスト側でテキストとして
//! 受け取れるので、テストの結果報告とデバッグ出力の両方に使える。
//!
//! 16550 UART の仕様については以下を参考にした:
//! https://wiki.osdev.org/Serial_Ports

use core::arch::asm;
use core::fmt;

/// COM1のベースアドレス。IBM PC互換機では0x3f8で固定されている
const COM1: u16 = 0x3f8;

/// 割り込み有効化レジスタ
const REG_INTERRUPT_ENABLE: u16 = COM1 + 1;
/// FIFO制御レジスタ
const REG_FIFO_CONTROL: u16 = COM1 + 2;
/// 通信線制御レジスタ
const REG_LINE_CONTROL: u16 = COM1 + 3;
/// モデム制御レジスタ
const REG_MODEM_CONTROL: u16 = COM1 + 4;
/// 通信線状態レジスタ
const REG_LINE_STATUS: u16 = COM1 + 5;

/// 送信バッファが空で、次の1byteを受け付けられる状態を示すbit
const LINE_STATUS_THR_EMPTY: u8 = 0x20;

/// `core::fmt::Write`を実装しただけのゼロサイズの型
///
/// 状態を持たない(ポート番号が固定なので)ため、`Serial`と書くだけで使える
pub struct Serial;

impl Serial {
    /// UARTを115200 baud / 8bit / パリティなし / stop bit 1 に設定する
    ///
    /// OVMFが既に初期化してくれていることが多いが、それに依存しないよう明示的に叩く。
    /// 二重に初期化しても害はない
    pub fn init() {
        unsafe {
            // 初期化中に割り込まれないよう、まず割り込みを止める
            outb(REG_INTERRUPT_ENABLE, 0x00);
            // DLABを立てると、先頭2つのレジスタがボーレート除数の設定窓に切り替わる
            outb(REG_LINE_CONTROL, 0x80);
            // 除数1 = 115200 baud (基準クロック115200Hzを1で割る)
            outb(COM1, 0x01);
            outb(REG_INTERRUPT_ENABLE, 0x00);
            // DLABを下ろしつつ 8bit/パリティなし/stop bit 1 を指定
            outb(REG_LINE_CONTROL, 0x03);
            // FIFOを有効化してクリアし、閾値を14byteにする
            outb(REG_FIFO_CONTROL, 0xc7);
            // DTR/RTSを立てて送受信可能であることを相手に伝える
            outb(REG_MODEM_CONTROL, 0x0b);
        }
    }
}

impl fmt::Write for Serial {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes() {
            // QEMUは`-serial stdio`のとき端末をrawモードにするため、
            // LFだけだと行頭に戻らず階段状に表示される。CRを補う
            if b == b'\n' {
                put_byte(b'\r');
            }
            put_byte(b);
        }
        Ok(())
    }
}

/// 送信バッファが空くのを待ってから1byte書き込む
fn put_byte(b: u8) {
    // SAFETY: COM1のレジスタを読み書きするだけ。UEFI上では常にring 0なのでI/Oは許可されている
    unsafe {
        while inb(REG_LINE_STATUS) & LINE_STATUS_THR_EMPTY == 0 {}
        outb(COM1, b);
    }
}

/// I/Oポートへ1byte書き込む
///
/// # Safety
/// 任意のデバイスを操作できるため、ポート番号と値の組が正しいことは呼び出し側の責任
unsafe fn outb(port: u16, data: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") data, options(nomem, nostack)) }
}

/// I/Oポートから1byte読み込む
///
/// # Safety
/// 読むだけでも副作用のあるデバイスが存在するため、ポート番号は呼び出し側の責任
unsafe fn inb(port: u16) -> u8 {
    let data: u8;
    unsafe { asm!("in al, dx", out("al") data, in("dx") port, options(nomem, nostack)) }
    data
}

/// シリアルへ出力する。`core::print!`と同じ感覚で使える
#[macro_export]
macro_rules! serial_print {
    ($($arg:tt)*) => {{
        use core::fmt::Write as _;
        // 画面と違い書き込みが失敗することはないので、結果は捨ててよい
        let _ = write!($crate::serial::Serial, $($arg)*);
    }};
}

/// シリアルへ改行付きで出力する
#[macro_export]
macro_rules! serial_println {
    () => { $crate::serial_print!("\n") };
    ($($arg:tt)*) => {{
        $crate::serial_print!($($arg)*);
        $crate::serial_print!("\n");
    }};
}
