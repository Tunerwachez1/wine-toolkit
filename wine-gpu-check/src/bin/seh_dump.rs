//! Read-only MINIDUMP_EXCEPTION_STREAM and module summary; no game execution.
use serde_json::{Value, json};
use std::{env, fs, io, path::Path};
fn slice(bytes: &[u8], offset: usize, size: usize) -> io::Result<&[u8]> {
    let end = offset
        .checked_add(size)
        .ok_or_else(|| io::Error::other("Range overflow"))?;
    bytes
        .get(offset..end)
        .ok_or_else(|| io::Error::other("Truncated minidump"))
}
fn u32_at(b: &[u8], o: usize) -> io::Result<u32> {
    Ok(u32::from_le_bytes(slice(b, o, 4)?.try_into().unwrap()))
}
fn u64_at(b: &[u8], o: usize) -> io::Result<u64> {
    Ok(u64::from_le_bytes(slice(b, o, 8)?.try_into().unwrap()))
}
fn string_at(b: &[u8], o: usize) -> io::Result<String> {
    let len = u32_at(b, o)? as usize;
    if !len.is_multiple_of(2) {
        return Err(io::Error::other("Odd UTF-16 byte count"));
    }
    let raw = slice(b, o + 4, len)?;
    let text: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    Ok(String::from_utf16_lossy(&text))
}
fn parse(b: &[u8]) -> io::Result<Value> {
    if slice(b, 0, 4)? != b"MDMP" {
        return Err(io::Error::other("Not a minidump"));
    }
    let count = u32_at(b, 8)? as usize;
    let directory = u32_at(b, 12)? as usize;
    let mut exception = None;
    let mut modules = None;
    let mut os = Value::Null;
    for i in 0..count {
        let entry = directory
            .checked_add(
                i.checked_mul(12)
                    .ok_or_else(|| io::Error::other("Directory overflow"))?,
            )
            .ok_or_else(|| io::Error::other("Directory overflow"))?;
        let kind = u32_at(b, entry)?;
        let size = u32_at(b, entry + 4)? as usize;
        let rva = u32_at(b, entry + 8)? as usize;
        let data = slice(b, rva, size)?;
        match kind {
            6 => {
                if size < 168 {
                    return Err(io::Error::other("Short exception stream"));
                }
                exception = Some(data)
            }
            4 => modules = Some(data),
            7 if size >= 24 => {
                os = json!({"architecture":u16::from_le_bytes([data[0],data[1]]),"major":u32_at(data,8)?,"minor":u32_at(data,12)?,"build":u32_at(data,16)?});
            }
            _ => (),
        }
    }
    let e = exception.ok_or_else(|| io::Error::other("No exception stream"))?;
    let code = u32_at(e, 8)?;
    let address = u64_at(e, 24)?;
    let n = u32_at(e, 32)? as usize;
    if n > 15 {
        return Err(io::Error::other("Too many exception parameters"));
    }
    let mut info = vec![];
    for i in 0..n {
        info.push(u64_at(e, 40 + i * 8)?)
    }
    let mut module = Value::Null;
    if let Some(m) = modules {
        let n = u32_at(m, 0)? as usize;
        for i in 0..n {
            let off = 4 + i * 108;
            let base = u64_at(m, off)?;
            let size = u32_at(m, off + 8)? as u64;
            if address >= base && address - base < size {
                let name = string_at(b, u32_at(m, off + 20)? as usize)?;
                let basename = name.rsplit(['\\', '/']).next().unwrap_or(&name);
                module = json!({"name":basename,"base":format!("0x{base:x}"),"rva":format!("0x{:x}",address-base),"image_size":size});
                break;
            }
        }
    }
    Ok(
        json!({"exception_code":format!("0x{code:08x}"),"exception_address":format!("0x{address:x}"),"flags":u32_at(e,12)?,"thread_id":u32_at(e,0)?,"exception_information":info.iter().map(|x|format!("0x{x:x}")).collect::<Vec<_>>(),"fault_module":module,"os":os}),
    )
}
fn main() {
    let result = (|| -> io::Result<()> {
        let p = env::args_os()
            .nth(1)
            .ok_or_else(|| io::Error::other("usage: seh_dump FILE.dmp"))?;
        let value = parse(&fs::read(Path::new(&p))?)?;
        println!("{}", serde_json::to_string_pretty(&value)?);
        Ok(())
    })();
    if let Err(e) = result {
        eprintln!("seh_dump: {e}");
        std::process::exit(1)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_short_and_non_dump() {
        assert!(parse(b"MDMP").is_err());
        assert!(parse(b"not a dump").is_err());
    }
    #[test]
    fn range_overflow_is_rejected() {
        assert!(slice(&[0; 4], usize::MAX, 2).is_err());
    }
    #[test]
    fn checks_utf16_lengths() {
        let b = [3, 0, 0, 0, 65, 0, 66];
        assert!(string_at(&b, 0).is_err());
    }
    #[test]
    fn decodes_exception_offsets() {
        let mut b = vec![0u8; 44 + 168];
        b[..4].copy_from_slice(b"MDMP");
        for (off, v) in [
            (8, 1u32),
            (12, 32),
            (32, 6),
            (36, 168),
            (40, 44),
            (52, 0xc0000005),
            (76, 2),
        ] {
            b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        }
        b[68..76].copy_from_slice(&0x100088ce9u64.to_le_bytes());
        b[84..92].copy_from_slice(&1u64.to_le_bytes());
        b[92..100].copy_from_slice(&0xdeedu64.to_le_bytes());
        let value = parse(&b).unwrap();
        assert_eq!(value["exception_code"], "0xc0000005");
        assert_eq!(value["exception_information"], json!(["0x1", "0xdeed"]));
    }
}
