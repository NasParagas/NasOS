default:
    just --list
build:
    cargo build --target x86_64-unknown-uefi
cp:
    cp ./target/x86_64-unknown-uefi/debug/nas.efi ./mnt/EFI/BOOT/BOOTX64.EFI
start:
    qemu-system-x86_64 -m 4G -bios third_party/ovmf/RELEASEX64_OVMF.fd -drive format=raw,file=fat:rw:mnt
test:
    CARGO_TARGET_X86_64_UNKNOWN_UEFI_RUNNER="bash scripts/qemu-runner.sh" cargo test
all:
    cargo build --target x86_64-unknown-uefi
    cp ./target/x86_64-unknown-uefi/debug/nas.efi ./mnt/EFI/BOOT/BOOTX64.EFI
    qemu-system-x86_64 -m 4G -bios third_party/ovmf/RELEASEX64_OVMF.fd -drive format=raw,file=fat:rw:mnt
