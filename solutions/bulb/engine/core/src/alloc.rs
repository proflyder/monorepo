use std::alloc::{GlobalAlloc, Layout, System};

pub const LARGE: usize = 1 << 20;

pub struct Allocator;

#[cfg(target_os = "macos")]
mod pages {
    use std::ffi::c_void;

    const PROT_READ: i32 = 1;
    const PROT_WRITE: i32 = 2;
    const MAP_PRIVATE: i32 = 2;
    const MAP_ANON: i32 = 0x1000;
    const PAGE: usize = 16384;

    unsafe extern "C" {
        fn mmap(
            addr: *mut c_void,
            len: usize,
            prot: i32,
            flags: i32,
            fd: i32,
            offset: i64,
        ) -> *mut c_void;
        fn munmap(addr: *mut c_void, len: usize) -> i32;
    }

    pub fn fits(size: usize, align: usize) -> bool {
        size >= super::LARGE && align <= PAGE
    }

    pub unsafe fn map(size: usize) -> *mut u8 {
        let p = unsafe {
            mmap(
                std::ptr::null_mut(),
                size,
                PROT_READ | PROT_WRITE,
                MAP_PRIVATE | MAP_ANON,
                -1,
                0,
            )
        };
        if p as isize == -1 {
            std::ptr::null_mut()
        } else {
            p.cast()
        }
    }

    pub unsafe fn unmap(ptr: *mut u8, size: usize) {
        unsafe {
            munmap(ptr.cast(), size);
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod pages {
    pub const fn fits(_: usize, _: usize) -> bool {
        false
    }

    pub const unsafe fn map(_: usize) -> *mut u8 {
        std::ptr::null_mut()
    }

    pub const unsafe fn unmap(_: *mut u8, _: usize) {}
}

#[must_use]
pub fn mapped(layout: Layout) -> bool {
    pages::fits(layout.size(), layout.align())
}

unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if mapped(layout) {
            unsafe { pages::map(layout.size()) }
        } else {
            unsafe { System.alloc(layout) }
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if mapped(layout) {
            unsafe { pages::map(layout.size()) }
        } else {
            unsafe { System.alloc_zeroed(layout) }
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if mapped(layout) {
            unsafe { pages::unmap(ptr, layout.size()) }
        } else {
            unsafe { System.dealloc(ptr, layout) }
        }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let Ok(next) = Layout::from_size_align(new_size, layout.align()) else {
            return std::ptr::null_mut();
        };
        if !mapped(layout) && !mapped(next) {
            return unsafe { System.realloc(ptr, layout, new_size) };
        }
        let fresh = unsafe { self.alloc(next) };
        if !fresh.is_null() {
            unsafe {
                std::ptr::copy_nonoverlapping(ptr, fresh, layout.size().min(new_size));
                self.dealloc(ptr, layout);
            }
        }
        fresh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(size: usize, grow: usize) {
        let a = Allocator;
        let layout = Layout::from_size_align(size, 8).unwrap();
        unsafe {
            let p = a.alloc_zeroed(layout);
            assert!(!p.is_null());
            assert!(std::slice::from_raw_parts(p, size).iter().all(|&b| b == 0));
            std::ptr::write_bytes(p, 7, size);
            let q = a.realloc(p, layout, grow);
            assert!(!q.is_null());
            let kept = size.min(grow);
            assert!(std::slice::from_raw_parts(q, kept).iter().all(|&b| b == 7));
            a.dealloc(q, Layout::from_size_align(grow, 8).unwrap());
        }
    }

    #[test]
    fn small_stays_in_system() {
        roundtrip(64, 4096);
    }

    #[test]
    fn crosses_the_threshold_both_ways() {
        roundtrip(LARGE - 8, LARGE * 3);
        roundtrip(LARGE * 3, 100);
        roundtrip(LARGE * 2, LARGE * 5);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn large_goes_to_pages() {
        assert!(mapped(Layout::from_size_align(LARGE, 16).unwrap()));
        assert!(!mapped(Layout::from_size_align(LARGE - 1, 16).unwrap()));
        assert!(!mapped(Layout::from_size_align(LARGE, 1 << 20).unwrap()));
    }
}
