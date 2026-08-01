//! QEMUを終了させるための仕組み
//!
//! テストは「QEMUの中で走ったプログラムが、ホスト側のcargoに成否を伝える」必要がある。
//! QEMUの`isa-debug-exit`デバイスは、指定したI/Oポートに値を書き込むと
//! QEMU自身がその値から計算した終了コードで終了してくれるので、これを通信路として使う。
//!
//! `isa-debug-exit`デバイスの既定値は`iobase=0x501, iosize=0x02`
//! 参考: https://gitlab.com/qemu-project/qemu/-/blob/master/hw/misc/debugexit.c#L59
//!
//! なおisa-debug-exitはデバッグ専用のため、QEMUのユーザ向けドキュメントには記載がない。
//! 仕様の出典はQEMUのソースそのもの:
//! https://gitlab.com/qemu-project/qemu/-/blob/master/hw/misc/debugexit.c
//!
//! ```c
//! static void debug_exit_write(void *opaque, hwaddr addr, uint64_t val,
//!                              unsigned width)
//! {
//!     qemu_system_shutdown_request_with_code(SHUTDOWN_CAUSE_GUEST_SHUTDOWN,
//!                                            (val << 1) | 1);
//! }
//! ```

use core::arch::asm;

/// `isa-debug-exit`のI/Oポート。runnerスクリプトの`iobase`と一致させる
const EXIT_PORT: u16 = 0x501;

/// QEMUに渡す終了理由
///
/// QEMUの終了コードは`(書き込んだ値 << 1) | 1`になる。
/// 0を書くと終了コードが1になり「異常終了」と区別できないため、
/// 意図的に0以外の値を選んでいる
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum QemuExitCode {
    /// QEMUの終了コードは33になる
    Success = 0x10,
    /// QEMUの終了コードは35になる
    Failed = 0x11,
}

/// QEMUを終了させる
///
/// 書き込んだ瞬間にQEMUのプロセスごと消えるので、この関数から戻ってくることはない。
/// 万一デバイスが無効で戻ってきた場合に備えて、その後は停止し続ける
pub fn exit_qemu(code: QemuExitCode) -> ! {
    // SAFETY: isa-debug-exitへの書き込み。実機では無意味だが害もない
    unsafe {
        asm!(
            "out dx, ax",
            in("dx") EXIT_PORT,
            in("ax") code as u16,
            options(nomem, nostack),
        )
    }
    loop {
        // 割り込みがあるまで停止
        unsafe { asm!("hlt") }
    }
}
