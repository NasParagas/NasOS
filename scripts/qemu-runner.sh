#!/usr/bin/env bash
#
# cargo test で呼び出す想定のスクリプト。
#
#   just test
#     -> CARGO_TARGET_X86_64_UNKNOWN_UEFI_RUNNER にこのスクリプトを指定して cargo test
#     -> tests/qemu.rs を .efi にビルド
#     -> このスクリプトに .efi のパスを渡して起動
#     -> FATイメージに載せてQEMUで起動し、終了コードを 0/1 に翻訳して返す
#
# QEMUの中のテストは `isa-debug-exit` に値を書いて終了する。
# QEMUの終了コードは `(書き込んだ値 << 1) | 1` になるので、
#   0x10 (Success) -> 33
#   0x11 (Failed)  -> 35
# となる。cargoは終了コード0だけを成功とみなすため変換が必要
set -uo pipefail

# cargo は勝手に`.efi`のパスを渡してくれるので、cargo 経由での実行ではここには入らないはず
if [ $# -lt 1 ]; then
    echo "usage: $0 <test-binary.efi>" >&2
    echo "This script is intended to run via cargo." >&2
    exit 1
fi

efi_path="$1"
# exit_qemuに到達しないとQEMUは永久に生き続ける
timeout_sec="${QEMU_TEST_TIMEOUT:-60}"
ovmf_path="third_party/ovmf/RELEASEX64_OVMF.fd"

if [ ! -f "$ovmf_path" ]; then
    echo "OVMFが見つかりません: $ovmf_path" >&2
    exit 1
fi

# テスト用の`.efi`を格納する場所
tmp_for_test="$(mktemp -d)"
trap 'rm -rf "$tmp_for_test"' EXIT
mkdir -p "$tmp_for_test/EFI/BOOT"
cp "$efi_path" "$tmp_for_test/EFI/BOOT/BOOTX64.EFI"

# stdinは/dev/nullに向ける。バックグラウンド実行しているプロセスが端末から
# 読もうとするとSIGTTINで停止してしまうため
qemu-system-x86_64 \
    -m 4G \
    -bios "$ovmf_path" \
    -drive format=raw,file=fat:rw:"$tmp_for_test" \
    -device isa-debug-exit,iobase=0xf4,iosize=0x04 \
    -serial stdio \
    -display none \
    -no-reboot \
    </dev/null &
qemu_pid=$!

# macOSには timeout(1) が無いので自前で見張る
(
    sleep "$timeout_sec"
    kill -9 "$qemu_pid" 2>/dev/null
) &
watchdog_pid=$!

# watchdogがQEMUをkillすると、bash自身が "Killed: 9 qemu-system-x86_64 ..." という
# ジョブの通知を出してしまう。紛らわしいので、待っている間だけ黙らせる。
# QEMU側は起動済みで元のstderrを掴んだままなので、QEMUの出力は失われない
exec 3>&2
exec 2>/dev/null
wait "$qemu_pid"
status=$?
exec 2>&3
exec 3>&-

kill "$watchdog_pid" 2>/dev/null
wait "$watchdog_pid" 2>/dev/null

case "$status" in
33)
    exit 0
    ;;
35)
    echo "テストが失敗しました" >&2
    exit 1
    ;;
137)
    echo "QEMUが${timeout_sec}秒応答しないため強制終了しました(テストがハングした可能性があります)" >&2
    exit 1
    ;;
*)
    echo "QEMUが予期しない終了コード ${status} で終了しました" >&2
    exit 1
    ;;
esac
