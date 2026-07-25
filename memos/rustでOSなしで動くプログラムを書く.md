## rustで、まずはOSがある前提で書いてみる

- システムコールはOSから呼ばれている
  - もともとOSがHWとSWを繋ぐためのミドルウェアだからね
- そして、OSはHWとそのHWに内蔵されたfirmwareをつかって動く
  - UEFIというfirmwareによってOSのプログラムがメモリに展開され実行される
  - UEFI自体はメインボード上のフラッシュメモリに書き込まれており、コンピューターのメモリアドレス空間上の特定の範囲にアクセスすると読めるように、メインボードの回路が組まれている
  - そしてCPUは電源が入ると、ある特定のアドレスからプログラムを読み込んで実行し始めるようになっている。CPUがそのアドレスを読み込む、というのは仕様で決まっている
  - UEFIのプログラムはまさにそこに置かれている
- 実行環境によって生成する機械語を切り替える必要があるため、rustでもコンパイル先のターゲットを切り替えるつようがある

```sh
$ rustup target list | grep uefi
aarch64-unknown-uefi
i686-unknown-uefi
x86_64-unknown-uefi
```

- target向けのrustup取得してbuildしてみる

```sh
$ rustup target add x86_64-unknown-uefi
$ cargo build --target x86_64-unknown-uefi
```

- 実行

```sh
$ cargo run --target x86_64-unknown-uefi
target/x86_64-unknown-uefi/debug/nas.efi: target/x86_64-unknown-uefi/debug/nas.efi: cannot execute binary file
```

- mac上では当然実行できない
- qemu上で実行しましょう
- の前に、用意されたfirmwareを使う

```sh
$ wget https://github.com/hikalium/wasabi/raw/main/third_party/ovmf/RELEASEX64_OVMF.f
```

- 実機ではメインボードのフラッシュメモリに焼きこまれているものだが、qemuは仮想なので、起動時にそれに当たるものを指定して起動する

```rust
fn main() {
    println!("Hello, world!");
    loop {}
}
```

```sh
$ cargo build --target x86_64-unknown-uefi
# UEFIIは/EFIBOOTBOOTX64.EFI を探してメモリに読み込むのでそこへ移動
$ mkdir -p mnt/EFI/BOOT
$ cp target/x86_64-unknown-uefi/debug/nas.efi mnt/EFI/BOOT/BOOTX64.EFI
$ qemu-system-x86_64 -bios third_party/ovmf/RELEASEX64_OVMF.fd -drive format=raw,file=fat:rw:mnt
```

- hello worldが出るはず

### (余談)qemu-

## OSがないという前提で書いてみる

- `std`とかはOSのシステムコールを使っているのでTODO
- `efi_main()`という関数名をEFIは勝手に見つけようとするので、`no_mangle`をつけて関数名を勝手に変えられないようにした上で`main()`ではなく`efi_main`を作ってあげる必要がある

## フレームバッファに何か描く

- UEFIの力を借りて画面の各ピクセルの色を自由に変更するための、フレームバッファのアドレスを手に入れることができる
- EFI Graphics Output Protocol 経由でフレームバッファ関連の情報をやり取りできる
- 各 Protocol には GUID が割り当てられていて、`locate_protocol(GUID)`で対応する Protocol へのポインタを取得できる
- EFI System Table という struct の中に `locate_protocol()` へのアドレスが記載されている
- EFI System Table を指すポインタは EFI アプリケーション(ここでいう`efi_main()`)の第二引数に渡されている

## EFI System Table, EFI Boot Services Table

opusより。ソースは後で確かめなければいけないけどかなり納得感はある

### 数字の根拠

Boot Services Table: 先頭に EFI_TABLE_HEADER（24バイト）があり、その後ろに関数ポインタが8バイトずつ並びます。LocateProtocol は仕様上38番目の関数ポインタなので、手前に37個。

24 + 37 × 8 = 320 バイト = u64 40個分

System Table: 同じくヘッダ24バイトのあと、FirmwareVendor、FirmwareRevision、コンソール系のハンドルとプロトコル6個、RuntimeServices と続いて、その次が BootServices。合計96バイト＝u64 12個分。

ちなみに FirmwareRevision は UINT32 なので4バイトですが、次のポインタを8バイト境界に揃えるためのパディングが4バイト入り、結果としてu64ひとつ分をきれいに占めます。だから全部u64で数えても辻褄が合う、というのはやや偶然に近いところがあります。

const _: () = assert!(...) はコンパイル時アサーション

構文としては3つの要素の組み合わせです。

const _: () = ...; — 名前を持たない定数項目。_ は「値そのものは要らない、評価だけしてほしい」という意味で、型が () なのは中身が値ではなく検査だから。
constの初期化式は必ずコンパイル時に評価される — つまり assert! が失敗すればコンパイルエラーになる。実行時には何も残らないのでコストはゼロ。
offset_of!（core::mem、Rust 1.77で安定化）— 構造体の先頭からそのフィールドまでのバイト数を返すマクロ。

### なぜこの保険が要るのか

_reserved0 のサイズが正しいかどうかは、コンパイラには検証しようがないからです。40を41と書き間違えても、UEFI仕様の数え方を間違えても、Rustは何の文句も言わずにコンパイルを通してしまいます。

そしてズレたまま実行すると、locate_protocol として呼び出すのは「関数ポインタが入っているはずだった場所の隣」——つまり全然別の関数、あるいはただのデータ。それをアドレスとみなしてジャンプするので、結果はハングか即リセットです。OSもデバッガもない環境で、しかも症状が「何も起きない」なので、原因にたどり着くのは相当つらい。

offset_of! のassertは、この**「発見が絶望的な実行時バグ」を「その場で分かるコンパイルエラー」に変換する**ためのもの。将来 _reserved0 を分割して途中のフィールドを追加したときにも、ズレた瞬間にビルドが止まってくれます。

なお前提として #[repr(C)] が必須です。Rustのデフォルト表現ではコンパイラがフィールドを自由に並べ替えてよいことになっているので、これを付けないとオフセットの計算自体が意味を失います。

## memo

- `EFIHandle`とは？

