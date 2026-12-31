use anyhow::{anyhow, Ok, Result};
use chrono::DateTime;
use memory_reader::{read_bytes, read_string};
use wasmi::{Caller, Extern, Memory, Val, ValType, F64};

pub mod memory_reader;

pub fn get_memory<T>(caller: &mut Caller<'_, T>) -> Option<Memory> {
    match caller.get_export("memory") {
        Some(Extern::Memory(memory)) => Some(memory),
        _ => None,
    }
}

fn wasm_range<T>(caller: &mut Caller<'_, T>, values: &[Val]) -> Result<(Memory, usize, usize)> {
    let offset: usize = values[0]
        .i32()
        .ok_or_else(|| anyhow!("expected to receive a i32 as the offset argument"))?
        .try_into()?;
    let length: usize = values[1]
        .i32()
        .ok_or_else(|| anyhow!("expected to receive a i32 as the length argument"))?
        .try_into()
        .ok()
        .filter(|&length: &usize| length > 0)
        .ok_or_else(|| anyhow!("expected the length argument to be strictly positive"))?;

    let memory = get_memory(caller).ok_or_else(|| anyhow!("could not get WASM memory"))?;
    Ok((memory, offset, length))
}

pub trait FromWasmValues<T> {
    const WASM_VALUE_COUNT: usize;

    fn get_wasm_value_types() -> &'static [ValType];
    fn from_wasm_values(caller: &mut Caller<'_, T>, values: &[Val]) -> Self;
}

pub trait TryFromWasmValues<T>
where
    Self: Sized,
{
    const WASM_VALUE_COUNT: usize;

    fn get_wasm_value_types() -> &'static [ValType];
    fn try_from_wasm_values(caller: &mut Caller<'_, T>, values: &[Val]) -> Result<Self>;
}

impl<T> TryFromWasmValues<T> for String {
    const WASM_VALUE_COUNT: usize = 2;

    fn get_wasm_value_types() -> &'static [ValType] {
        &[ValType::I32, ValType::I32]
    }

    fn try_from_wasm_values(caller: &mut Caller<'_, T>, values: &[Val]) -> Result<Self> {
        let (memory, offset, length) = wasm_range(caller, values)?;
        read_string(&memory, caller, offset, length)
            .ok_or_else(|| anyhow!("could not read string from WASM memory"))
    }
}

impl<T> TryFromWasmValues<T> for DateTime<chrono_tz::Tz> {
    const WASM_VALUE_COUNT: usize = 1;

    fn get_wasm_value_types() -> &'static [ValType] {
        &[ValType::F64]
    }

    fn try_from_wasm_values(_caller: &mut Caller<'_, T>, values: &[Val]) -> Result<Self> {
        use chrono::TimeZone;
        let seconds_since_1970 = values[0]
            .f64()
            .ok_or_else(|| anyhow!("expected to receive a f64"))?
            .to_float();
        let full_seconds = seconds_since_1970.floor() as i64;
        let nanos_remainder = ((seconds_since_1970 - full_seconds as f64) * (10f64.powi(9))) as u32;
        let date_time: DateTime<chrono_tz::Tz> = chrono_tz::UTC
            .timestamp_opt(full_seconds, nanos_remainder)
            .single()
            .ok_or_else(|| {
                anyhow!("could not convert naive date time into date time with timestamp")
            })?;

        Ok(date_time)
    }
}

impl<T> TryFromWasmValues<T> for Vec<u8> {
    const WASM_VALUE_COUNT: usize = 2;

    fn get_wasm_value_types() -> &'static [ValType] {
        &[ValType::I32, ValType::I32]
    }

    fn try_from_wasm_values(caller: &mut Caller<'_, T>, values: &[Val]) -> Result<Self> {
        let (memory, offset, length) = wasm_range(caller, values)?;
        read_bytes(&memory, caller, offset, length)
            .ok_or_else(|| anyhow!("could not read bytes from WASM memory"))
    }
}

impl<T, U> FromWasmValues<T> for Option<U>
where
    U: TryFromWasmValues<T>,
{
    const WASM_VALUE_COUNT: usize = U::WASM_VALUE_COUNT;

    fn get_wasm_value_types() -> &'static [ValType] {
        U::get_wasm_value_types()
    }

    fn from_wasm_values(caller: &mut Caller<'_, T>, values: &[Val]) -> Self {
        U::try_from_wasm_values(caller, values).ok()
    }
}

macro_rules! impl_from_wasm_values {
    ($ty:ty, $val_type:ident, |$val:ident| $value:expr) => {
        impl<T> FromWasmValues<T> for $ty {
            const WASM_VALUE_COUNT: usize = 1;

            fn get_wasm_value_types() -> &'static [ValType] {
                &[ValType::$val_type]
            }

            fn from_wasm_values(_caller: &mut Caller<'_, T>, values: &[Val]) -> Self {
                let $val = &values[0];
                $value
            }
        }
    };
}

impl_from_wasm_values!(i32, I32, |val| val.i32().unwrap());
impl_from_wasm_values!(i64, I64, |val| val.i64().unwrap());
impl_from_wasm_values!(f32, F32, |val| val.f32().unwrap().to_float());
impl_from_wasm_values!(f64, F64, |val| val.f64().unwrap().to_float());
impl_from_wasm_values!(F64, F64, |val| val.f64().unwrap());

pub trait ToWasmValue {
    const WASM_VALUE_TYPE: ValType;

    fn to_wasm_value(&self) -> Val;
}

macro_rules! impl_to_wasm_value {
    ($ty:ty, $val_type:ident, |$val:ident| $value:expr) => {
        impl ToWasmValue for $ty {
            const WASM_VALUE_TYPE: ValType = ValType::$val_type;

            fn to_wasm_value(&self) -> Val {
                let $val = self;
                $value
            }
        }
    };
}

impl_to_wasm_value!(i32, I32, |v| Val::I32(*v));
impl_to_wasm_value!(i64, I64, |v| Val::I64(*v));
impl_to_wasm_value!(F64, F64, |v| Val::F64(*v));
impl_to_wasm_value!(f32, F32, |v| Val::F32((*v).into()));

pub trait WasmFunctionReturnType {
    const WASM_TYPES: &'static [ValType];

    fn write_return_values(self, function_name: &str, results: &mut [::wasmi::Val]);
}

impl<T> WasmFunctionReturnType for T
where
    T: ToWasmValue,
{
    const WASM_TYPES: &'static [ValType] = &[T::WASM_VALUE_TYPE];

    fn write_return_values(self, _function_name: &str, results: &mut [wasmi::Val]) {
        results[0] = self.to_wasm_value();
    }
}

impl WasmFunctionReturnType for () {
    const WASM_TYPES: &'static [ValType] = &[];

    fn write_return_values(self, _function_name: &str, _results: &mut [wasmi::Val]) {}
}

macro_rules! impl_result_return_type {
    ($ty:ty, $wasm_types:expr, $err:expr, |$val:ident| $ok:expr) => {
        impl WasmFunctionReturnType for Result<$ty> {
            const WASM_TYPES: &'static [ValType] = $wasm_types;

            fn write_return_values(self, function_name: &str, results: &mut [wasmi::Val]) {
                use std::result::Result::Ok;

                match self {
                    Ok($val) => {
                        results[0] = $ok;
                    }
                    Err(err) => {
                        log::warn!("error while calling {}: {}", function_name, err);
                        results[0] = $err;
                    }
                }
            }
        }
    };
}

impl_result_return_type!(
    i32,
    &[<i32 as ToWasmValue>::WASM_VALUE_TYPE],
    Val::I32(-1),
    |val| Val::I32(val)
);
impl_result_return_type!(
    i64,
    &[<i64 as ToWasmValue>::WASM_VALUE_TYPE],
    Val::I64(-1),
    |val| Val::I64(val)
);
impl_result_return_type!(f32, &[ValType::F32], Val::F32((-1.0).into()), |val| {
    Val::F32(val.into())
});
impl_result_return_type!(F64, &[ValType::F64], Val::F64(F64::from(-1.0)), |val| {
    Val::F64(val)
});

impl WasmFunctionReturnType for Result<()> {
    const WASM_TYPES: &'static [ValType] = &[];

    fn write_return_values(self, function_name: &str, _results: &mut [wasmi::Val]) {
        if let Err(err) = self {
            log::warn!("error while calling {}: {}", function_name, err);
        }
    }
}
