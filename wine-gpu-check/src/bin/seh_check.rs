#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "../seh/probe.rs"]
mod probe;
fn main() {
    #[cfg(all(windows, target_arch = "x86_64"))]
    probe::main();
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        eprintln!("seh_check requires Windows x64; build --target x86_64-pc-windows-gnu");
    }
}
#[cfg(test)]
mod tests {
    #[repr(C)]
    struct RuntimeFunction {
        begin: u32,
        end: u32,
        unwind: u32,
    }
    #[repr(C, align(16))]
    struct Context([u8; 1232]);
    #[test]
    fn ffi_layouts() {
        assert_eq!(std::mem::size_of::<RuntimeFunction>(), 12);
        assert_eq!(std::mem::size_of::<Context>(), 1232);
        assert_eq!(std::mem::align_of::<Context>(), 16);
    }
}
