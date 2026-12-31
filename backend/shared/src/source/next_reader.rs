use anyhow::{bail, Context, Result};
use postcard::from_bytes;
use std::convert::TryInto;
use wasmi::{AsContext, Memory};

pub fn read_next_raw(memory: &Memory, store: &impl AsContext, ptr: i32) -> Result<Vec<u8>> {
    if ptr < 0 {
        eprintln!("pointer = {ptr}");

        match ptr {
            -2 => bail!("Unimplemented"),
            -3 => bail!("RequestError"),
            _ => bail!("Unknown error"),
        }
    }

    let mut tag_bytes = [0u8; 4];
    memory
        .read(store, ptr as usize, &mut tag_bytes)
        .context("Failed to read memory header")?;

    let tag = i32::from_le_bytes(tag_bytes);

    let memory_len = memory.data_size(store);
    let ptr = ptr as usize;

    if tag == -1 {
        let mut hdr = [0u8; 8];
        memory
            .read(store, ptr + 4, &mut hdr)
            .context("Failed to read memory error header")?;

        let _cap = i32::from_le_bytes(hdr[0..4].try_into().unwrap()) as usize;
        let total_len = i32::from_le_bytes(hdr[4..8].try_into().unwrap());

        if total_len < 12 {
            bail!("Invalid next error result length: {total_len}");
        }
        let total_len = total_len as usize;
        ptr.checked_add(total_len)
            .filter(|&end| end <= memory_len)
            .with_context(|| {
                format!("next error result exceeds memory: {total_len} bytes at {ptr}")
            })?;

        let mut buf = vec![0u8; total_len];
        memory.read(store, ptr, &mut buf)?;

        let msg = String::from_utf8_lossy(&buf[12..]).to_string();
        bail!(msg);
    }

    let total_len = tag;
    if total_len < 8 {
        bail!("Invalid next result length: {total_len}");
    }
    let len = total_len as usize;
    ptr.checked_add(len)
        .filter(|&end| end <= memory_len)
        .with_context(|| format!("next result exceeds memory: {len} bytes at {ptr}"))?;

    let mut cap_bytes = [0u8; 4];
    memory
        .read(store, ptr + 4, &mut cap_bytes)
        .context("Failed to read memory length header")?;
    let _cap = i32::from_le_bytes(cap_bytes) as usize;

    let mut buffer = vec![0u8; len];
    memory.read(store, ptr, &mut buffer)?;

    Ok(buffer[8..].to_vec())
}
/// Read WASM result pointer and deserialize using `postcard`
/// T: type of Ok result
pub fn read_next<T: serde::de::DeserializeOwned>(
    memory: &Memory,
    store: &impl AsContext,
    ptr: i32,
) -> Result<T> {
    let buffer = read_next_raw(memory, store, ptr)?;
    from_bytes::<T>(&buffer)
        .map_err(|err| {
            eprintln!("Error = {err}");
            eprintln!("capture = {:?}", String::from_utf8(buffer));

            err
        })
        .context("Deserialize failed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasmi::{Engine, MemoryType, Store};

    fn setup() -> (Store<()>, Memory) {
        let engine = Engine::default();
        let mut store = Store::new(&engine, ());
        let memory = Memory::new(&mut store, MemoryType::new(1, None)).expect("memory");
        (store, memory)
    }

    fn put_i32(bytes: &mut [u8], offset: usize, value: i32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn ok_result_reads_only_the_declared_length() {
        let (mut store, memory) = setup();
        let ptr = 16usize;
        let payload = [1u8, 2, 3, 4];
        let mut data = vec![0xAAu8; 32];
        put_i32(&mut data, 0, (8 + payload.len()) as i32);
        put_i32(&mut data, 4, payload.len() as i32);
        data[8..8 + payload.len()].copy_from_slice(&payload);
        memory.write(&mut store, ptr, &data).unwrap();

        let result = read_next_raw(&memory, &store, ptr as i32).expect("ok result");
        assert_eq!(result, payload);
    }

    #[test]
    fn error_result_reads_only_the_declared_length() {
        let (mut store, memory) = setup();
        let ptr = 16usize;
        let message = "boom";
        let mut data = vec![0xAAu8; 32];
        put_i32(&mut data, 0, -1);
        put_i32(&mut data, 4, message.len() as i32);
        put_i32(&mut data, 8, (12 + message.len()) as i32);
        data[12..12 + message.len()].copy_from_slice(message.as_bytes());
        memory.write(&mut store, ptr, &data).unwrap();

        let err = read_next_raw(&memory, &store, ptr as i32).expect_err("error result");
        assert_eq!(err.to_string(), message);
    }

    #[test]
    fn malformed_short_lengths_return_errors() {
        let (mut store, memory) = setup();
        let ptr = 16usize;

        let mut ok_short = vec![0u8; 32];
        put_i32(&mut ok_short, 0, 7);
        put_i32(&mut ok_short, 4, 0);
        memory.write(&mut store, ptr, &ok_short).unwrap();
        assert!(read_next_raw(&memory, &store, ptr as i32).is_err());

        let mut err_short = vec![0u8; 32];
        put_i32(&mut err_short, 0, -1);
        put_i32(&mut err_short, 4, 0);
        put_i32(&mut err_short, 8, 11);
        memory.write(&mut store, ptr, &err_short).unwrap();
        assert!(read_next_raw(&memory, &store, ptr as i32).is_err());
    }
}
