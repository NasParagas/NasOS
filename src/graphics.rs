//! 画面描画まわり

use core::cmp::min;
use core::fmt::Write;

use crate::font::{FONT, FONT_HEIGHT, FONT_WIDTH};

/// 2次元の画像を抽象化したインターフェース
pub trait Bitmap {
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
pub struct VramBufferInfo {
    pub buf: *mut u8,
    pub width: i64,
    pub height: i64,
    pub pixels_per_line: i64,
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
pub fn draw_str<T: Bitmap>(buf: &mut T, x: i64, y: i64, color: u32, s: &str) {
    // 書き込み位置を進める処理はDisplayWriterと同じなので、そちらに任せる
    let _ = DisplayWriter::new(buf, x, y, color).write_str(s);
}

/// カーソルを保持して、続きから文字を書いていくためのwriter
///
/// `core::fmt::Write`を実装しているので`write!`/`writeln!`マクロが使える。
/// `no_std`にはヒープが無く`format!`(結果を`String`で返す)が使えないため、
/// 「フォーマット結果を1文字ずつ受け取って、その場で描画する」この形を取る。
/// バッファもアロケータも要らない
pub struct DisplayWriter<'a, T: Bitmap> {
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
    pub fn new(buf: &'a mut T, x: i64, y: i64, color: u32) -> Self {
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
