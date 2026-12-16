use crate::value::Value;
use std::collections::HashMap;
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicU64, Ordering},
};

struct Allocation {
    bytes: Vec<u8>,
    alignment: usize,
}
#[derive(Default)]
struct State {
    live: HashMap<u64, Allocation>,
    allocated: usize,
    peak: usize,
    allocations: u64,
    frees: u64,
    failed: u64,
}
static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);
fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State::default()))
}
fn arity(name: &str, a: &[Value], n: usize) -> Result<(), String> {
    if a.len() == n {
        Ok(())
    } else {
        Err(format!(
            "Memory.{} expects {} arguments but received {}.",
            name,
            n,
            a.len()
        ))
    }
}
fn integer(name: &str, v: &Value) -> Result<i64, String> {
    if let Value::Int(n) = v {
        Ok(*n)
    } else {
        Err(format!("Memory.{} expects integer arguments.", name))
    }
}
fn handle(name: &str, v: &Value) -> Result<u64, String> {
    if let Value::MemoryHandle(id) = v {
        Ok(*id)
    } else {
        Err(format!("Memory.{} expects a memory handle.", name))
    }
}
fn bounds(
    name: &str,
    a: &[Value],
    offset_index: usize,
    len: usize,
) -> Result<(u64, usize), String> {
    let id = handle(name, &a[0])?;
    let off = integer(name, &a[offset_index])?;
    if off < 0 {
        return Err("Memory offset must be nonnegative.".into());
    }
    let off = off as usize;
    let s = state()
        .lock()
        .map_err(|_| "Memory registry is unavailable.")?;
    let m = s
        .live
        .get(&id)
        .ok_or("Memory handle is invalid or has already been released.")?;
    if off.checked_add(len).is_none_or(|end| end > m.bytes.len()) {
        return Err("Memory access exceeds allocation boundaries.".into());
    }
    Ok((id, off))
}
pub fn call(name: &str, a: &[Value]) -> Result<Value, String> {
    match name {
        "attach" => {
            arity(name, a, 1)?;
            super::stdlib_process_memory::attach(&a[0])
        }
        "detach" => {
            arity(name, a, 1)?;
            super::stdlib_process_memory::detach(&a[0])
        }
        "is_attached" => {
            arity(name, a, 1)?;
            Ok(Value::Bool(super::stdlib_process_memory::is_attached(
                &a[0],
            )?))
        }
        "process_info" => {
            arity(name, a, 1)?;
            super::stdlib_process_memory::process_info(&a[0])
        }
        "get_regions" => {
            if !(1..=2).contains(&a.len()) {
                return Err(
                    "Memory.get_regions expects a process handle and optional named filters."
                        .into(),
                );
            }
            super::stdlib_process_memory::get_regions(&a[0], a.get(1))
        }
        "read" => {
            arity(name, a, 3)?;
            let address = integer(name, &a[1])?;
            let length = usize::try_from(integer(name, &a[2])?)
                .map_err(|_| "Memory.read length must be nonnegative.")?;
            let bytes = super::stdlib_process_memory::read_bytes(&a[0], address, length)?;
            Ok(Value::List(
                bytes
                    .into_iter()
                    .map(|byte| Value::Int(byte as i64))
                    .collect(),
            ))
        }
        "write" => {
            arity(name, a, 3)?;
            let address = integer(name, &a[1])?;
            let bytes = byte_list(name, &a[2])?;
            super::stdlib_process_memory::write_bytes(&a[0], address, &bytes)?;
            Ok(Value::None)
        }
        "allocate" => {
            if !(1..=2).contains(&a.len()) {
                return Err("Memory.allocate expects size and optional options.".into());
            }
            let n = integer(name, &a[0])?;
            if n <= 0 {
                if let Ok(mut s) = state().lock() {
                    s.failed += 1;
                }
                return Err("MemoryError: Allocation size must be greater than zero.".into());
            }
            let size = usize::try_from(n).map_err(|_| "Memory allocation size is too large.")?;
            if size > 268_435_456 {
                if let Ok(mut s) = state().lock() {
                    s.failed += 1;
                }
                return Err("Memory allocation exceeds the 256 MiB limit.".into());
            }
            let align = if a.len() == 2 {
                if let Value::Dictionary(e) = &a[1] {
                    e.iter()
                        .find_map(|(k, v)| {
                            if k == &Value::from("alignment") {
                                Some(integer(name, v))
                            } else {
                                None
                            }
                        })
                        .transpose()?
                        .unwrap_or(1) as usize
                } else {
                    return Err("Memory.allocate options must be a Dictionary.".into());
                }
            } else {
                1
            };
            if align == 0 || !align.is_power_of_two() || align > 4096 {
                return Err("Memory alignment must be a power of two from 1 to 4096.".into());
            }
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let mut s = state()
                .lock()
                .map_err(|_| "Memory registry is unavailable.")?;
            let mut bytes = Vec::new();
            if bytes.try_reserve_exact(size).is_err() {
                s.failed += 1;
                return Err("MemoryError: the allocator could not satisfy this request.".into());
            }
            bytes.resize(size, 0);
            s.allocated += size;
            s.peak = s.peak.max(s.allocated);
            s.allocations += 1;
            s.live.insert(
                id,
                Allocation {
                    bytes,
                    alignment: align,
                },
            );
            Ok(Value::MemoryHandle(id))
        }
        "free" => {
            arity(name, a, 1)?;
            let id = handle(name, &a[0])?;
            let mut s = state()
                .lock()
                .map_err(|_| "Memory registry is unavailable.")?;
            let m = s
                .live
                .remove(&id)
                .ok_or("Memory handle has already been released or is invalid.")?;
            s.allocated -= m.bytes.len();
            s.frees += 1;
            Ok(Value::None)
        }
        "is_valid" => {
            arity(name, a, 1)?;
            if matches!(a[0], Value::ProcessHandle(_)) {
                return Ok(Value::Bool(super::stdlib_process_memory::is_attached(
                    &a[0],
                )?));
            }
            let id = handle(name, &a[0])?;
            Ok(Value::Bool(
                state()
                    .lock()
                    .map_err(|_| "Memory registry is unavailable.")?
                    .live
                    .contains_key(&id),
            ))
        }
        "address" => {
            if !(1..=2).contains(&a.len()) {
                return Err("Memory.address expects a handle and optional offset.".into());
            }
            let off = if a.len() == 2 {
                integer(name, &a[1])?
            } else {
                0
            };
            let id = handle(name, &a[0])?;
            let s = state()
                .lock()
                .map_err(|_| "Memory registry is unavailable.")?;
            let allocation = s
                .live
                .get(&id)
                .ok_or("Memory handle is invalid or has already been released.")?;
            if off < 0 || off as usize > allocation.bytes.len() {
                return Err("Memory access exceeds allocation boundaries.".into());
            }
            let address = allocation.bytes.as_ptr() as usize + off as usize;
            Ok(Value::Int(i64::try_from(address).map_err(
                |_| "Memory address cannot be represented by Nova Int.",
            )?))
        }
        "read_at" => {
            arity(name, a, 2)?;
            let address = usize::try_from(integer(name, &a[0])?)
                .map_err(|_| "Memory address must be nonnegative.")?;
            let length = usize::try_from(integer(name, &a[1])?)
                .map_err(|_| "Memory length must be nonnegative.")?;
            let s = state()
                .lock()
                .map_err(|_| "Memory registry is unavailable.")?;
            let allocation = s
                .live
                .values()
                .find(|allocation| {
                    let base = allocation.bytes.as_ptr() as usize;
                    address >= base
                        && address
                            .checked_add(length)
                            .is_some_and(|end| end <= base.saturating_add(allocation.bytes.len()))
                })
                .ok_or("Memory address is not within a live Nova allocation.")?;
            let offset = address - allocation.bytes.as_ptr() as usize;
            Ok(Value::List(
                allocation.bytes[offset..offset + length]
                    .iter()
                    .map(|b| Value::Int(*b as i64))
                    .collect(),
            ))
        }
        "write_at" => {
            arity(name, a, 2)?;
            let address = usize::try_from(integer(name, &a[0])?)
                .map_err(|_| "Memory address must be nonnegative.")?;
            let Value::List(data) = &a[1] else {
                return Err("Memory.write_at expects a List of byte values.".into());
            };
            let mut bytes = Vec::with_capacity(data.len());
            for value in data {
                let byte = integer(name, value)?;
                if !(0..=255).contains(&byte) {
                    return Err("Memory byte values must be from 0 to 255.".into());
                }
                bytes.push(byte as u8);
            }
            let mut s = state()
                .lock()
                .map_err(|_| "Memory registry is unavailable.")?;
            let allocation = s
                .live
                .values_mut()
                .find(|allocation| {
                    let base = allocation.bytes.as_ptr() as usize;
                    address >= base
                        && address
                            .checked_add(bytes.len())
                            .is_some_and(|end| end <= base.saturating_add(allocation.bytes.len()))
                })
                .ok_or("Memory address is not within a live Nova allocation.")?;
            let offset = address - allocation.bytes.as_ptr() as usize;
            allocation.bytes[offset..offset + bytes.len()].copy_from_slice(&bytes);
            Ok(Value::None)
        }
        "get_info" => {
            arity(name, a, 1)?;
            if matches!(a[0], Value::ProcessHandle(_)) {
                return super::stdlib_process_memory::process_info(&a[0]);
            }
            let id = handle(name, &a[0])?;
            let s = state()
                .lock()
                .map_err(|_| "Memory registry is unavailable.")?;
            let m = s
                .live
                .get(&id)
                .ok_or("Memory handle is invalid or has already been released.")?;
            Ok(Value::Dictionary(vec![
                ("id".into(), (id as i64).into()),
                ("size".into(), (m.bytes.len() as i64).into()),
                ("used".into(), (m.bytes.len() as i64).into()),
                ("alignment".into(), (m.alignment as i64).into()),
                ("valid".into(), true.into()),
                ("type".into(), "NovaOwned".into()),
            ]))
        }
        "get_stats" => {
            arity(name, a, 0)?;
            let s = state()
                .lock()
                .map_err(|_| "Memory registry is unavailable.")?;
            Ok(Value::Dictionary(vec![
                ("allocated".into(), (s.allocated as i64).into()),
                ("allocation_count".into(), (s.live.len() as i64).into()),
                ("peak_usage".into(), (s.peak as i64).into()),
                ("total_allocations".into(), (s.allocations as i64).into()),
                ("total_deallocations".into(), (s.frees as i64).into()),
                ("failed_allocations".into(), (s.failed as i64).into()),
                (
                    "available".into(),
                    ((268_435_456usize.saturating_sub(s.allocated)) as i64).into(),
                ),
            ]))
        }
        "read_bytes" => {
            arity(name, a, 3)?;
            let n = usize::try_from(integer(name, &a[2])?)
                .map_err(|_| "Memory length must be nonnegative.")?;
            if matches!(a[0], Value::ProcessHandle(_)) {
                let address = integer(name, &a[1])?;
                let bytes = super::stdlib_process_memory::read_bytes(&a[0], address, n)?;
                return Ok(Value::List(
                    bytes.into_iter().map(|b| Value::Int(b as i64)).collect(),
                ));
            }
            let (id, o) = bounds(name, a, 1, n)?;
            let s = state().lock().unwrap();
            Ok(Value::List(
                s.live[&id].bytes[o..o + n]
                    .iter()
                    .map(|b| Value::Int(*b as i64))
                    .collect(),
            ))
        }
        "write_bytes" => {
            arity(name, a, 3)?;
            let bytes = byte_list(name, &a[2])?;
            if matches!(a[0], Value::ProcessHandle(_)) {
                let address = integer(name, &a[1])?;
                super::stdlib_process_memory::write_bytes(&a[0], address, &bytes)?;
                return Ok(Value::None);
            }
            let (id, o) = bounds(name, a, 1, bytes.len())?;
            state().lock().unwrap().live.get_mut(&id).unwrap().bytes[o..o + bytes.len()]
                .copy_from_slice(&bytes);
            Ok(Value::None)
        }
        "copy" => {
            arity(name, a, 5)?;
            let n = usize::try_from(integer(name, &a[4])?)
                .map_err(|_| "Memory length must be nonnegative.")?;
            let (si, so) = bounds(name, &a[2..4], 1, n)?;
            let di = handle(name, &a[0])?;
            let doff = usize::try_from(integer(name, &a[1])?)
                .map_err(|_| "Memory offset must be nonnegative.")?;
            let mut s = state().lock().unwrap();
            let dlen = s
                .live
                .get(&di)
                .ok_or("Invalid destination handle.")?
                .bytes
                .len();
            if doff.checked_add(n).is_none_or(|x| x > dlen) {
                return Err("Memory access exceeds allocation boundaries.".into());
            }
            let tmp = s.live[&si].bytes[so..so + n].to_vec();
            s.live.get_mut(&di).unwrap().bytes[doff..doff + n].copy_from_slice(&tmp);
            Ok(Value::None)
        }
        "compare" => {
            arity(name, a, 5)?;
            let n = usize::try_from(integer(name, &a[4])?)
                .map_err(|_| "Memory length must be nonnegative.")?;
            let (i, x) = bounds(name, &a[..3], 1, n)?;
            let (j, y) = bounds(name, &[a[2].clone(), a[3].clone()], 1, n)?;
            let s = state().lock().unwrap();
            Ok(Value::Bool(
                s.live[&i].bytes[x..x + n] == s.live[&j].bytes[y..y + n],
            ))
        }
        "read_u8" => typed_read("read_uint8", a),
        "read_u32" => typed_read("read_uint32", a),
        "read_u64" => typed_read("read_uint64", a),
        "read_f32" => typed_read("read_float32", a),
        "read_f64" => typed_read("read_float64", a),
        "write_u8" => typed_write("write_uint8", a),
        "write_u32" => typed_write("write_uint32", a),
        "write_u64" => typed_write("write_uint64", a),
        "write_f32" => typed_write("write_float32", a),
        "write_f64" => typed_write("write_float64", a),
        _ if name.starts_with("read_") => typed_read(name, a),
        _ if name.starts_with("write_") => typed_write(name, a),
        _ => Err(format!("Memory has no function '{}'.", name)),
    }
}
fn width(t: &str) -> Result<usize, String> {
    match t {
        "int8" | "uint8" => Ok(1),
        "int16" | "uint16" => Ok(2),
        "int32" | "uint32" | "float32" => Ok(4),
        "int64" | "uint64" | "float64" => Ok(8),
        _ => Err("Unsupported memory type.".into()),
    }
}
fn typed_read(name: &str, a: &[Value]) -> Result<Value, String> {
    arity(name, a, 2)?;
    let t = name.strip_prefix("read_").unwrap();
    let n = width(t)?;
    let bytes = if matches!(a[0], Value::ProcessHandle(_)) {
        let address = integer(name, &a[1])?;
        super::stdlib_process_memory::read_bytes(&a[0], address, n)?
    } else {
        let (id, offset) = bounds(name, a, 1, n)?;
        let s = state().lock().unwrap();
        s.live[&id].bytes[offset..offset + n].to_vec()
    };
    decode_typed(t, &bytes)
}

fn decode_typed(t: &str, bytes: &[u8]) -> Result<Value, String> {
    let n = width(t)?;
    if bytes.len() != n {
        return Err("Memory returned an unexpected number of bytes.".into());
    }
    let mut raw = [0u8; 8];
    raw[..n].copy_from_slice(bytes);
    Ok(match t {
        "int8" => Value::Int(bytes[0] as i8 as i64),
        "uint8" => Value::Int(bytes[0] as i64),
        "int16" => Value::Int(i16::from_le_bytes(raw[..2].try_into().unwrap()) as i64),
        "uint16" => Value::Int(u16::from_le_bytes(raw[..2].try_into().unwrap()) as i64),
        "int32" => Value::Int(i32::from_le_bytes(raw[..4].try_into().unwrap()) as i64),
        "uint32" => Value::Int(u32::from_le_bytes(raw[..4].try_into().unwrap()) as i64),
        "int64" => Value::Int(i64::from_le_bytes(raw)),
        "uint64" => Value::Int(
            i64::try_from(u64::from_le_bytes(raw))
                .map_err(|_| "uint64 value exceeds Nova Int range.")?,
        ),
        "float32" => Value::Float(f32::from_le_bytes(raw[..4].try_into().unwrap()) as f64),
        "float64" => Value::Float(f64::from_le_bytes(raw)),
        _ => unreachable!(),
    })
}

fn typed_write(name: &str, a: &[Value]) -> Result<Value, String> {
    arity(name, a, 3)?;
    let t = name.strip_prefix("write_").unwrap();
    let n = width(t)?;
    let raw = match t {
        "float32" => {
            let Value::Float(x) = a[2] else {
                return Err("Expected Float value.".into());
            };
            (x as f32).to_le_bytes().to_vec()
        }
        "float64" => {
            let Value::Float(x) = a[2] else {
                return Err("Expected Float value.".into());
            };
            x.to_le_bytes().to_vec()
        }
        _ => {
            let x = integer(name, &a[2])?;
            let bits = n * 8;
            let signed = t.starts_with("int");
            let (lo, hi) = if signed {
                (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
            } else {
                (0, (1i128 << bits) - 1)
            };
            if (x as i128) < lo || (x as i128) > hi {
                return Err("Value is outside the range of the requested memory type.".into());
            }
            x.to_le_bytes()[..n].to_vec()
        }
    };
    if matches!(a[0], Value::ProcessHandle(_)) {
        let address = integer(name, &a[1])?;
        super::stdlib_process_memory::write_bytes(&a[0], address, &raw)?;
        return Ok(Value::None);
    }
    let (id, o) = bounds(name, a, 1, n)?;
    state().lock().unwrap().live.get_mut(&id).unwrap().bytes[o..o + n].copy_from_slice(&raw);
    Ok(Value::None)
}

fn byte_list(name: &str, value: &Value) -> Result<Vec<u8>, String> {
    let Value::List(data) = value else {
        return Err(format!("Memory.{} expects a List of byte values.", name));
    };
    let mut bytes = Vec::with_capacity(data.len());
    for value in data {
        let byte = integer(name, value)?;
        if !(0..=255).contains(&byte) {
            return Err("Memory byte values must be from 0 to 255.".into());
        }
        bytes.push(byte as u8);
    }
    Ok(bytes)
}
