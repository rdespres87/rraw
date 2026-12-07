//! Isolated Objective-C CoreML FFI (`MLModel`, `MLMultiArray`, `MLDictionaryFeatureProvider`).

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod ffi_impl {
    use std::ffi::{CStr, CString};
    use std::path::Path;

    use objc2::msg_send;
    use objc2::rc::autoreleasepool;
    use objc2::runtime::{AnyClass, AnyObject};

    use crate::descriptor::CoreMlError;
    use crate::hardware::CoreMlComputeUnits;

    #[link(name = "CoreML", kind = "framework")]
    extern "C" {}

    #[link(name = "Foundation", kind = "framework")]
    extern "C" {}

    const ML_MULTI_ARRAY_FLOAT16: isize = 65_552;
    const ML_MULTI_ARRAY_FLOAT32: isize = 65_568;

    fn read_strides(ma: *mut AnyObject, ndim: usize) -> Result<Vec<usize>, CoreMlError> {
        // SAFETY: `ma` is a valid MLMultiArray; `strides` returns an NSArray<NSNumber*>.
        let strides_arr: *mut AnyObject = unsafe { msg_send![ma, strides] };
        if strides_arr.is_null() {
            return Err(CoreMlError::PredictionFailed(
                "MLMultiArray strides is null".to_string(),
            ));
        }
        // SAFETY: `strides_arr` is a valid NSArray.
        let len: usize = unsafe { msg_send![strides_arr, count] };
        if len != ndim {
            return Err(CoreMlError::PredictionFailed(format!(
                "MLMultiArray strides rank mismatch: expected {ndim}, got {len}"
            )));
        }
        let mut strides = Vec::with_capacity(ndim);
        for idx in 0..ndim {
            // SAFETY: `idx < len` was checked above.
            let num: *mut AnyObject = unsafe { msg_send![strides_arr, objectAtIndex: idx] };
            // SAFETY: `num` is a valid NSNumber.
            let s: isize = unsafe { msg_send![num, integerValue] };
            if s < 0 {
                return Err(CoreMlError::PredictionFailed(
                    "negative MLMultiArray stride".to_string(),
                ));
            }
            strides.push(s as usize);
        }
        Ok(strides)
    }

    fn is_compact_row_major(shape: &[usize], strides: &[usize]) -> bool {
        let mut expected = 1_usize;
        for (&dim, &stride) in shape.iter().rev().zip(strides.iter().rev()) {
            if stride != expected {
                return false;
            }
            expected = expected.saturating_mul(dim);
        }
        true
    }

    fn strided_offset(indices: &[usize], strides: &[usize]) -> usize {
        indices
            .iter()
            .zip(strides.iter())
            .fold(0_usize, |acc, (&i, &s)| acc + i * s)
    }

    fn copy_to_strided_f32(dst: *mut f32, src: &[f32], shape: &[usize], strides: &[usize]) {
        if is_compact_row_major(shape, strides) {
            // SAFETY: `src.len()` matches compact `shape` and `dst` is valid for `src.len()` elements.
            unsafe {
                std::ptr::copy_nonoverlapping(src.as_ptr(), dst, src.len());
            }
            return;
        }
        let mut idx = vec![0_usize; shape.len()];
        for &val in src {
            let off = strided_offset(&idx, strides);
            // SAFETY: `off` is within the strided MLMultiArray allocation.
            unsafe {
                *dst.add(off) = val;
            }
            for d in (0..shape.len()).rev() {
                idx[d] += 1;
                if idx[d] < shape[d] {
                    break;
                }
                idx[d] = 0;
            }
        }
    }

    fn copy_from_strided(
        src_raw: *const std::ffi::c_void,
        dtype: isize,
        shape: &[usize],
        strides: &[usize],
        out: &mut [f32],
    ) -> Result<(), CoreMlError> {
        let compact = is_compact_row_major(shape, strides);
        match dtype {
            ML_MULTI_ARRAY_FLOAT32 => {
                let ptr = src_raw.cast::<f32>();
                if compact {
                    // SAFETY: `ptr` points to `out.len()` compact f32 elements inside `autoreleasepool`.
                    unsafe {
                        std::ptr::copy_nonoverlapping(ptr, out.as_mut_ptr(), out.len());
                    }
                } else {
                    let mut idx = vec![0_usize; shape.len()];
                    for dst in out.iter_mut() {
                        let off = strided_offset(&idx, strides);
                        // SAFETY: `off` is within the strided MLMultiArray allocation.
                        *dst = unsafe { *ptr.add(off) };
                        for d in (0..shape.len()).rev() {
                            idx[d] += 1;
                            if idx[d] < shape[d] {
                                break;
                            }
                            idx[d] = 0;
                        }
                    }
                }
            }
            ML_MULTI_ARRAY_FLOAT16 => {
                let ptr = src_raw.cast::<u16>();
                if compact {
                    // SAFETY: `ptr` points to `out.len()` compact f16 elements inside `autoreleasepool`.
                    let raw = unsafe { std::slice::from_raw_parts(ptr, out.len()) };
                    for (dst, &bits) in out.iter_mut().zip(raw.iter()) {
                        *dst = f16_bits_to_f32(bits);
                    }
                } else {
                    let mut idx = vec![0_usize; shape.len()];
                    for dst in out.iter_mut() {
                        let off = strided_offset(&idx, strides);
                        // SAFETY: `off` is within the strided MLMultiArray allocation.
                        let bits = unsafe { *ptr.add(off) };
                        *dst = f16_bits_to_f32(bits);
                        for d in (0..shape.len()).rev() {
                            idx[d] += 1;
                            if idx[d] < shape[d] {
                                break;
                            }
                            idx[d] = 0;
                        }
                    }
                }
            }
            _ => {
                return Err(CoreMlError::PredictionFailed(format!(
                    "unsupported output MLMultiArray dataType: {dtype}"
                )));
            }
        }
        Ok(())
    }

    fn f16_bits_to_f32(bits: u16) -> f32 {
        let sign = ((bits & 0x8000) as u32) << 16;
        let exp = (bits >> 10) & 0x1F;
        let mant = (bits & 0x03FF) as u32;
        let f_bits = if exp == 0 {
            if mant == 0 {
                sign
            } else {
                let mut m = mant;
                let mut e = 127 - 14;
                while (m & 0x0400) == 0 {
                    m <<= 1;
                    e -= 1;
                }
                m &= 0x03FF;
                sign | ((e as u32) << 23) | (m << 13)
            }
        } else if exp == 31 {
            sign | 0x7F80_0000 | (mant << 13)
        } else {
            sign | (((exp as u32) + (127 - 15)) << 23) | (mant << 13)
        };
        f32::from_bits(f_bits)
    }

    fn get_class(name: &CStr) -> Result<&'static AnyClass, CoreMlError> {
        AnyClass::get(name).ok_or_else(|| {
            CoreMlError::PlatformUnsupported(format!(
                "Objective-C class {} unavailable",
                name.to_string_lossy()
            ))
        })
    }

    fn nsstring(s: &str) -> Result<*mut AnyObject, CoreMlError> {
        let c_str = CString::new(s).map_err(|e| CoreMlError::InvalidInput(e.to_string()))?;
        let cls = get_class(c"NSString")?;
        // SAFETY: `c_str` is a valid NUL-terminated C string and `stringWithUTF8String:` returns an autoreleased NSString or nil.
        let ptr: *mut AnyObject = unsafe { msg_send![cls, stringWithUTF8String: c_str.as_ptr()] };
        if ptr.is_null() {
            return Err(CoreMlError::InvalidInput(
                "NSString allocation failed".to_string(),
            ));
        }
        Ok(ptr)
    }

    fn nserror_message(err_ns: *mut AnyObject) -> String {
        if err_ns.is_null() {
            return "unknown CoreML error".to_string();
        }
        // SAFETY: `err_ns` is a non-null NSError instance from an out-error pointer.
        let desc: *mut AnyObject = unsafe { msg_send![err_ns, localizedDescription] };
        if desc.is_null() {
            return "unknown CoreML error".to_string();
        }
        // SAFETY: `desc` is a non-null NSString; `UTF8String` returns a NUL-terminated pointer valid for the autorelease pool.
        let cstr: *const std::ffi::c_char = unsafe { msg_send![desc, UTF8String] };
        if cstr.is_null() {
            return "unknown CoreML error".to_string();
        }
        // SAFETY: `cstr` is non-null and NUL-terminated.
        unsafe { CStr::from_ptr(cstr) }
            .to_string_lossy()
            .into_owned()
    }

    fn load_mlmodel(path: &Path, units: CoreMlComputeUnits) -> Result<*mut AnyObject, CoreMlError> {
        if !path.exists() {
            return Err(CoreMlError::ModelNotFound(path.display().to_string()));
        }
        let path_str = path
            .to_str()
            .ok_or_else(|| CoreMlError::InvalidInput("non-UTF-8 model path".to_string()))?;
        let path_ns = nsstring(path_str)?;
        let url_cls = get_class(c"NSURL")?;
        // SAFETY: `path_ns` is a valid NSString; `fileURLWithPath:` returns an autoreleased NSURL or nil.
        let url: *mut AnyObject = unsafe { msg_send![url_cls, fileURLWithPath: path_ns] };
        if url.is_null() {
            return Err(CoreMlError::InvalidInput("invalid model URL".to_string()));
        }

        let cfg_cls = get_class(c"MLModelConfiguration")?;
        // SAFETY: `alloc`/`init`/`autorelease` produces a valid autoreleased MLModelConfiguration.
        let cfg: *mut AnyObject = unsafe {
            let obj: *mut AnyObject = msg_send![cfg_cls, alloc];
            let obj: *mut AnyObject = msg_send![obj, init];
            msg_send![obj, autorelease]
        };
        let units_val: isize = match units {
            CoreMlComputeUnits::CpuOnly => 0,
            CoreMlComputeUnits::CpuAndGpu => 1,
            CoreMlComputeUnits::All => 2,
            CoreMlComputeUnits::CpuAndNeuralEngine => 3,
        };
        // SAFETY: `cfg` is a valid MLModelConfiguration and `units_val` is a valid MLComputeUnits enum value.
        unsafe {
            let _: () = msg_send![cfg, setComputeUnits: units_val];
        }

        let ml_cls = get_class(c"MLModel")?;
        let mut err_ns: *mut AnyObject = std::ptr::null_mut();
        // SAFETY: `url`, `cfg`, and `&mut err_ns` are valid Objective-C arguments for `modelWithContentsOfURL:configuration:error:`.
        let model: *mut AnyObject = unsafe {
            msg_send![ml_cls, modelWithContentsOfURL: url, configuration: cfg, error: &mut err_ns]
        };
        if model.is_null() {
            return Err(CoreMlError::CompilationFailed(
                path.display().to_string(),
                nserror_message(err_ns),
            ));
        }
        Ok(model)
    }

    fn cached_mlmodel(
        path: &Path,
        units: CoreMlComputeUnits,
    ) -> Result<*mut AnyObject, CoreMlError> {
        static CACHE: std::sync::OnceLock<
            std::sync::Mutex<std::collections::HashMap<(std::path::PathBuf, u8), usize>>,
        > = std::sync::OnceLock::new();
        let unit_code: u8 = match units {
            CoreMlComputeUnits::CpuOnly => 0,
            CoreMlComputeUnits::CpuAndGpu => 1,
            CoreMlComputeUnits::All => 2,
            CoreMlComputeUnits::CpuAndNeuralEngine => 3,
        };
        let key = (path.to_path_buf(), unit_code);
        let cache = CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
        let mut guard = cache.lock().map_err(|_| {
            CoreMlError::PredictionFailed("MLModel cache lock poisoned".to_string())
        })?;
        if let Some(&ptr) = guard.get(&key) {
            return Ok(ptr as *mut AnyObject);
        }
        let model = load_mlmodel(path, units)?;
        // SAFETY: `model` is a valid non-null `MLModel` retained for process lifetime in `CACHE`.
        unsafe {
            let _: *mut AnyObject = msg_send![model, retain];
        }
        guard.insert(key, model as usize);
        Ok(model)
    }

    pub(crate) fn verify_model_loadable(
        path: &Path,
        units: CoreMlComputeUnits,
    ) -> Result<(), CoreMlError> {
        autoreleasepool(|_| {
            let _ = load_mlmodel(path, units)?;
            Ok(())
        })
    }

    /// Parameters for strided CoreML tensor inference supporting distinct input and output shapes.
    pub(crate) struct TensorPredictRequest<'a> {
        pub path: &'a Path,
        pub units: CoreMlComputeUnits,
        pub input_name: &'a str,
        pub output_name: &'a str,
        pub input_shape: &'a [usize],
        pub output_shape: &'a [usize],
        pub input_data: &'a [f32],
    }

    pub(crate) fn predict_f32_tensor(
        path: &Path,
        units: CoreMlComputeUnits,
        input_name: &str,
        output_name: &str,
        shape: &[usize],
        input_data: &[f32],
    ) -> Result<Vec<f32>, CoreMlError> {
        predict_f32_tensor_shaped(&TensorPredictRequest {
            path,
            units,
            input_name,
            output_name,
            input_shape: shape,
            output_shape: shape,
            input_data,
        })
    }

    pub(crate) fn predict_f32_tensor_shaped(
        req: &TensorPredictRequest<'_>,
    ) -> Result<Vec<f32>, CoreMlError> {
        let shape = req.input_shape;
        let out_shape = req.output_shape;
        let input_data = req.input_data;
        let expected_len = shape
            .iter()
            .try_fold(1_usize, |acc, &d| acc.checked_mul(d))
            .ok_or_else(|| CoreMlError::InvalidInput("tensor shape overflow".to_string()))?;
        let expected_out_len = out_shape
            .iter()
            .try_fold(1_usize, |acc, &d| acc.checked_mul(d))
            .ok_or_else(|| CoreMlError::InvalidInput("output tensor shape overflow".to_string()))?;
        if shape.is_empty() || out_shape.is_empty() || expected_len != input_data.len() {
            return Err(CoreMlError::InvalidTensorShape {
                expected: shape.to_vec(),
                actual: vec![input_data.len()],
            });
        }

        autoreleasepool(|_| {
            let model = cached_mlmodel(req.path, req.units)?;
            let arr_cls = get_class(c"NSMutableArray")?;
            let num_cls = get_class(c"NSNumber")?;
            // SAFETY: `NSMutableArray` `alloc`/`init`/`autorelease` is valid in Foundation.
            let shape_arr: *mut AnyObject = unsafe {
                let obj: *mut AnyObject = msg_send![arr_cls, alloc];
                let obj: *mut AnyObject = msg_send![obj, init];
                msg_send![obj, autorelease]
            };
            for &dim in shape {
                // SAFETY: `NSNumber numberWithUnsignedLongLong:` returns an autoreleased NSNumber.
                let num: *mut AnyObject =
                    unsafe { msg_send![num_cls, numberWithUnsignedLongLong: dim as u64] };
                // SAFETY: `shape_arr` and `num` are valid Objective-C objects.
                unsafe {
                    let _: () = msg_send![shape_arr, addObject: num];
                }
            }

            let ma_cls = get_class(c"MLMultiArray")?;
            let mut err_ns: *mut AnyObject = std::ptr::null_mut();
            // SAFETY: `MLMultiArray` `initWithShape:dataType:error:` creates an array of `expected_len` f32 elements.
            let ma: *mut AnyObject = unsafe {
                let obj: *mut AnyObject = msg_send![ma_cls, alloc];
                let obj: *mut AnyObject = msg_send![
                    obj,
                    initWithShape: shape_arr,
                    dataType: ML_MULTI_ARRAY_FLOAT32,
                    error: &mut err_ns
                ];
                if !obj.is_null() {
                    msg_send![obj, autorelease]
                } else {
                    obj
                }
            };
            if ma.is_null() {
                return Err(CoreMlError::PredictionFailed(nserror_message(err_ns)));
            }

            // SAFETY: `ma` has `expected_len` Float32 elements; `dataPointer` returns `^v` (`*mut c_void`).
            let data_ptr_raw: *mut std::ffi::c_void = unsafe { msg_send![ma, dataPointer] };
            let data_ptr = data_ptr_raw.cast::<f32>();
            if data_ptr.is_null() {
                return Err(CoreMlError::PredictionFailed(
                    "MLMultiArray dataPointer is null".to_string(),
                ));
            }
            let in_strides = read_strides(ma, shape.len())?;
            copy_to_strided_f32(data_ptr, input_data, shape, &in_strides);

            let in_ns = nsstring(req.input_name)?;
            let dict_cls = get_class(c"NSDictionary")?;
            // SAFETY: `dictionaryWithObject:forKey:` creates an autoreleased dictionary.
            let dict: *mut AnyObject =
                unsafe { msg_send![dict_cls, dictionaryWithObject: ma, forKey: in_ns] };
            let fp_cls = get_class(c"MLDictionaryFeatureProvider")?;
            let mut err_fp: *mut AnyObject = std::ptr::null_mut();
            // SAFETY: `initWithDictionary:error:` constructs an autoreleased feature provider.
            let fp: *mut AnyObject = unsafe {
                let obj: *mut AnyObject = msg_send![fp_cls, alloc];
                let obj: *mut AnyObject =
                    msg_send![obj, initWithDictionary: dict, error: &mut err_fp];
                if !obj.is_null() {
                    msg_send![obj, autorelease]
                } else {
                    obj
                }
            };
            if fp.is_null() {
                return Err(CoreMlError::PredictionFailed(nserror_message(err_fp)));
            }

            let mut err_pred: *mut AnyObject = std::ptr::null_mut();
            // SAFETY: `model` and `fp` are valid CoreML objects; `predictionFromFeatures:error:` returns an autoreleased provider or nil.
            let result: *mut AnyObject =
                unsafe { msg_send![model, predictionFromFeatures: fp, error: &mut err_pred] };
            if result.is_null() {
                return Err(CoreMlError::PredictionFailed(nserror_message(err_pred)));
            }

            let out_ns = nsstring(req.output_name)?;
            // SAFETY: `result` is a valid MLFeatureProvider.
            let feat: *mut AnyObject = unsafe { msg_send![result, featureValueForName: out_ns] };
            if feat.is_null() {
                return Err(CoreMlError::PredictionFailed(format!(
                    "output feature '{}' missing",
                    req.output_name
                )));
            }
            // SAFETY: `feat` is a non-null MLFeatureValue.
            let out_ma: *mut AnyObject = unsafe { msg_send![feat, multiArrayValue] };
            if out_ma.is_null() {
                return Err(CoreMlError::PredictionFailed(
                    "output feature is not an MLMultiArray".to_string(),
                ));
            }
            // SAFETY: `out_ma` is a valid MLMultiArray; `dataType`, `count`, and `dataPointer` (`^v`) are valid selectors.
            let (dtype, count, out_ptr_raw): (isize, isize, *const std::ffi::c_void) = unsafe {
                (
                    msg_send![out_ma, dataType],
                    msg_send![out_ma, count],
                    msg_send![out_ma, dataPointer],
                )
            };
            if count <= 0 || out_ptr_raw.is_null() {
                return Err(CoreMlError::PredictionFailed(
                    "unexpected empty output MLMultiArray buffer".to_string(),
                ));
            }
            let count_usize = count as usize;
            if count_usize != expected_out_len || count_usize > 64 * 1024 * 1024 {
                return Err(CoreMlError::PredictionFailed(format!(
                    "output MLMultiArray count mismatch: expected {expected_out_len}, got {count_usize}"
                )));
            }
            let out_strides = read_strides(out_ma, out_shape.len())?;
            let mut out = vec![0.0_f32; count_usize];
            copy_from_strided(out_ptr_raw, dtype, out_shape, &out_strides, &mut out)?;
            Ok(out)
        })
    }
}

#[cfg(not(target_os = "macos"))]
mod ffi_impl {
    use std::path::Path;

    use crate::descriptor::CoreMlError;
    use crate::hardware::CoreMlComputeUnits;

    pub(crate) fn verify_model_loadable(
        _path: &Path,
        _units: CoreMlComputeUnits,
    ) -> Result<(), CoreMlError> {
        Err(CoreMlError::PlatformUnsupported(
            "CoreML is only available on macOS".to_string(),
        ))
    }

    pub(crate) struct TensorPredictRequest<'a> {
        pub path: &'a Path,
        pub units: CoreMlComputeUnits,
        pub input_name: &'a str,
        pub output_name: &'a str,
        pub input_shape: &'a [usize],
        pub output_shape: &'a [usize],
        pub input_data: &'a [f32],
    }

    pub(crate) fn predict_f32_tensor(
        _path: &Path,
        _units: CoreMlComputeUnits,
        _input_name: &str,
        _output_name: &str,
        _shape: &[usize],
        _input_data: &[f32],
    ) -> Result<Vec<f32>, CoreMlError> {
        Err(CoreMlError::PlatformUnsupported(
            "CoreML is only available on macOS".to_string(),
        ))
    }

    pub(crate) fn predict_f32_tensor_shaped(
        _req: &TensorPredictRequest<'_>,
    ) -> Result<Vec<f32>, CoreMlError> {
        Err(CoreMlError::PlatformUnsupported(
            "CoreML is only available on macOS".to_string(),
        ))
    }
}

pub(crate) use ffi_impl::{
    predict_f32_tensor, predict_f32_tensor_shaped, verify_model_loadable, TensorPredictRequest,
};
