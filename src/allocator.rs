//! allocator の実装
//!
//! allocator は以下2つの役割を期待される
//! allocate: 確保すべき領域の大きさを受け取り、確保された領域の先頭のバイトに対応するアドレスを返す
//! deallocate: 解放すべき領域の先頭のアドレスを受け取り、その領域が次回以降の確保で使えるようにする
//! もちろん重複したメモリ領域を allocate してはいけない
//!
//! rust において、`alloc` crate は allocator
//! が存在する環境であれば機能し、それ以外のOSの機能に依存しない
//! なので、ひとまず alloc crate が求めるインターフェース⇩に沿う実装をする
//! https://doc.rust-lang.org/core/alloc/trait.GlobalAlloc.html
//!
//! 上記の `core::alloc::GlobalAlloc` という trait が alloc crate の期待する allocator
//! のインターフェース
//!
//! pub unsafe trait GlobalAlloc {
//! // Required methods
//! unsafe fn alloc(&self, layout: Layout) -> *mut u8;
//! unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout);
//!
//! `Layout` は以下を表す構造体
//! - allocate/deallocate されるべきメモリ領域の大きさ(byte)
//! - alignment...その領域の開始アドレスが何バイトの倍数となるべきか
//!
//! (実装の方向性)
//! - allocator は、空き領域を要素とするリストを保持する
//! - `alloc()` が呼ばれたら、空き領域を順に確認し、渡された layout の size と align
//! を満たす空き領域が見つかったら、その分だけ保持している空き領域の size を減らす
//! (このとき、空き領域を末尾から割り当てるようにすることで size のみ変更すればよいことになる)
//! - 切り出した領域の先頭アドレスを return
//! - `dealloc()` が来たら、そのメモリ領域を空き領域のリストに追加する(上書きしても良いようにする)
//! - もちろん可変配列は使えない。ので、リンクリスト的に
//!
//! 呼び出し前
//!
//! self_addr                                              self.end_addr()                     
//! │                                                                    │                     
//! ▼                                                                    ▼                     
//! ┌────────────┬───────────────────────────────────────────────────────┐                     
//! │ Header self│                    空き                               │                    
//! └────────────┴───────────────────────────────────────────────────────┘                  
//! ├────32B ────┤                                                                            
//! ├──────────────────────── self.size ─────────────────────────────────┤  
//!
//!
//! 呼び出し後
//! 末尾から切り出すので selfのアドレスもリスト上の位置も変わらず、self.size を減らすだけ
//!
//! self_addr              A-32     A                  A+size      旧 end_addr
//! │                        │      │                     │              │
//! ▼                        ▼      ▼                     ▼              ▼
//! ┌────────────┬───────────┬──────┬─────────────────────┬──────────────┐
//! │ Header self│  空き(残) │Header│      payload        │ Header pad   │
//! │            │           │alloc │       (size)        │  + 余り      │
//! └────────────┴───────────┴──────┴─────────────────────┴──────────────┘
//!                          ├─32B──┤                     ├── slack ─────┤
//!                          ├─ header_for_allocated.size ┤
//! ├────新 self.size ───────┤
//!
//! A = allocated_addr（呼び出し元に返るアドレス）

extern crate alloc;
use crate::result::Result;
use alloc::boxed::Box;
use core::cell::RefCell;
use core::cmp::max;
use core::fmt;
use core::{alloc::Layout, mem::size_of};

/// 2 のべき乗に切り上げる
pub fn round_up_to_nearest_pow2(v: usize) -> Result<usize> {
    1usize
        .checked_shl(usize::BITS - v.wrapping_sub(1).leading_zeros())
        .ok_or("Out of range")
}

pub const LAYOUT_PAGE_4KB: Layout = unsafe { Layout::from_size_align_unchecked(4096, 4096) };

/// allocator が持つリストの要素である、空き領域の先頭につける
struct Header {
    /// 次の空き領域への Header
    next_header: Option<Box<Header>>,
    /// この Header がついている要素に含まれる空き領域
    size: usize,
    /// この Header がついている要素が割り当て済みかどうか
    is_allocated: bool,
    /// TODO: ?
    _reserved: usize,
}

const HEADER_SIZE: usize = size_of::<Header>();
// Box(8) + usize(8) + bool(1) + usize(8) = 25, 8 の倍数で alignment されて 32byte
const _: () = assert!(HEADER_SIZE == 32);

impl Header {
    /// もともとその空き領域に含まれていた Header の size + 求められている領域の (size + header size) + align
    /// TODO: align はなぜ必要？
    fn can_provide(&self, size: usize, align: usize) -> bool {
        self.size >= size + HEADER_SIZE * 2 + align
    }
    fn is_allocated(&self) -> bool {
        self.is_allocated
    }
    /// header + 領域のサイズ

    fn end_addr(&self) -> usize {
        self as *const Header as usize + self.size
    }
    ///
    unsafe fn new_from_addr(addr: usize) -> Box<Header> {
        //
        let header = addr as *mut Header;
        header.write(Header {
            next_header: None,
            size: 0,
            is_allocated: false,
            _reserved: 0,
        });
        Box::from_raw(addr as *mut Header)
    }

    /// 与えられた addr から HEADER_SIZE 分戻った位置の address を返す
    unsafe fn from_allocated_region(addr: *mut u8) -> Box<Header> {
        let header_addr = addr.sub(HEADER_SIZE) as *mut Header;
        Box::from_raw(header_addr)
    }

    /// TODO:
    fn provide(&mut self, size: usize, align: usize) -> Option<*mut u8> {
        // 2 のべき乗かつ 32 以上 -> size % 32 == 0 (TODO: why(まあ header の alignment のためではあるのだけれど))
        let size = max(round_up_to_nearest_pow2(size).ok()?, HEADER_SIZE);
        // alignment の下限を 32 に (TODO: why(同上))
        let align = max(align, HEADER_SIZE);
        // その領域が割り当て済み or size が足らず、割り当て不可の場合は skip
        if self.is_allocated() || !self.can_provide(size, align) {
            None
        } else {
            let mut size_used = 0;
            // 要求サイズから先頭アドレスを計算し、ビット演算で align (下位 log2(align) ビットを0で mask )
            let allocated_payload_addr = (self.end_addr() - size) & !(align - 1);
            // 先ほど割り当てた領域の HEADER_SIZE 分前のアドレスから header を書き込み (TODO:合ってる？)
            let mut header_for_allocated: Box<Header> =
                unsafe { Self::new_from_addr(allocated_payload_addr - HEADER_SIZE) };
            header_for_allocated.is_allocated = true;
            header_for_allocated.size = size + HEADER_SIZE;
            size_used += header_for_allocated.size;
            header_for_allocated.next_header = self.next_header.take();
            if header_for_allocated.end_addr() != self.end_addr() {
                let mut header_for_padding =
                    unsafe { Self::new_from_addr(header_for_allocated.end_addr()) };
                header_for_padding.is_allocated = false;
                header_for_padding.size = self.end_addr() - header_for_allocated.end_addr();
                size_used += header_for_padding.size;
                header_for_padding.next_header = header_for_allocated.next_header.take();
                header_for_allocated.next_header = Some(header_for_padding);
            }
            assert!(self.size >= size_used + HEADER_SIZE);
            self.size -= size_used;
            self.next_header = Some(header_for_allocated);
            Some(allocated_payload_addr as *mut u8)
        }
    }
}

impl Drop for Header {
    fn drop(&mut self) {
        panic!("Header should not be dropped!");
    }
}

impl fmt::Debug for Header {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "Header @ {:#018X} {{ size: {:#018X}, is_allocated: {} }}",
            self as *const Header as usize,
            self.size,
            self.is_allocated()
        )
    }
}

pub struct FirstFitAllocator {
    first_header: RefCell<Option<Box<Header>>>,
}

#[global_allocator]
pub str

