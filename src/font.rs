//! `font.txt`をコンパイル時に解釈して得たビットマップフォント

/// フォント1文字ぶんのセルの大きさ(px)
pub const FONT_WIDTH: i64 = 8;
pub const FONT_HEIGHT: i64 = 16;

/// `font.txt`をコンパイル時に解釈したビットマップフォント
///
/// `FONT[文字コード][行]`が、その行8ドットぶんのビットマスク。最上位bitが左端のドットに対応する。
/// 256文字 x 16byte = 4KBがそのままバイナリのread only領域に載る
pub static FONT: [[u8; FONT_HEIGHT as usize]; 256] = parse_font(include_str!("../font.txt"));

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
///
/// `parse_font`の内部で使うだけだが、単体でテストしたいので公開している
pub const fn hex_digit(c: u8) -> usize {
    match c {
        b'0'..=b'9' => (c - b'0') as usize,
        b'a'..=b'f' => (c - b'a' + 10) as usize,
        b'A'..=b'F' => (c - b'A' + 10) as usize,
        _ => panic!("フォント定義に16進数でない文字がある"),
    }
}
