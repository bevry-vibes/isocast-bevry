//! Dynamic native ONNX Runtime session wrapper.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};

/// ONNX tensor element type codes used by the shim.
pub const TYPE_FLOAT: i32 = 1;
pub const TYPE_INT32: i32 = 6;
pub const TYPE_INT64: i32 = 7;

/// One input tensor.
pub enum OrtInput {
    F32 { shape: Vec<i64>, data: Vec<f32> },
    I32 { shape: Vec<i64>, data: Vec<i32> },
    I64 { shape: Vec<i64>, data: Vec<i64> },
}

/// One output tensor copied out of ONNX Runtime.
pub struct OrtOutput {
    pub shape: Vec<i64>,
    pub kind: i32,
    pub bytes: Vec<u8>,
}

impl OrtOutput {
    pub fn as_f32(&self) -> Result<&[f32]> {
        if self.kind != TYPE_FLOAT {
            bail!("ONNX output is not float32");
        }
        Ok(unsafe {
            std::slice::from_raw_parts(self.bytes.as_ptr() as *const f32, self.bytes.len() / 4)
        })
    }

    pub fn as_i64(&self) -> Result<&[i64]> {
        if self.kind != TYPE_INT64 {
            bail!("ONNX output is not int64");
        }
        Ok(unsafe {
            std::slice::from_raw_parts(self.bytes.as_ptr() as *const i64, self.bytes.len() / 8)
        })
    }

    pub fn as_i32(&self) -> Result<&[i32]> {
        if self.kind != TYPE_INT32 {
            bail!("ONNX output is not int32");
        }
        Ok(unsafe {
            std::slice::from_raw_parts(self.bytes.as_ptr() as *const i32, self.bytes.len() / 4)
        })
    }
}

unsafe extern "C" {
    fn isocast_ort_open(
        library: *const c_char,
        model: *const c_char,
        threads: c_int,
        error: *mut *mut c_char,
    ) -> *mut c_void;
    fn isocast_ort_close(handle: *mut c_void);
    fn isocast_ort_run(
        handle: *mut c_void,
        n_inputs: c_int,
        names: *const *const c_char,
        types: *const c_int,
        ranks: *const c_int,
        shapes: *const i64,
        datas: *const *const c_void,
        byte_lens: *const usize,
        output_name: *const c_char,
        out_type: *mut c_int,
        out_rank: *mut c_int,
        out_shape: *mut i64,
        out_data: *mut *mut c_void,
        out_bytes: *mut usize,
        error: *mut *mut c_char,
    ) -> c_int;
    fn isocast_ort_run_many(
        handle: *mut c_void,
        n_inputs: c_int,
        names: *const *const c_char,
        types: *const c_int,
        ranks: *const c_int,
        shapes: *const i64,
        datas: *const *const c_void,
        byte_lens: *const usize,
        n_outputs: c_int,
        output_names: *const *const c_char,
        out_types: *mut c_int,
        out_ranks: *mut c_int,
        out_shapes: *mut i64,
        out_datas: *mut *mut c_void,
        out_bytes: *mut usize,
        error: *mut *mut c_char,
    ) -> c_int;
    fn isocast_ort_free(pointer: *mut c_void);
}

fn take_error(error: *mut c_char) -> String {
    if error.is_null() {
        return "unknown ONNX Runtime error".into();
    }
    let message = unsafe { CStr::from_ptr(error) }
        .to_string_lossy()
        .into_owned();
    unsafe { isocast_ort_free(error as *mut c_void) };
    message
}

/// Locate an ONNX Runtime shared library.
pub fn find_onnxruntime() -> Result<PathBuf> {
    if let Ok(value) = std::env::var("ISOCAST_ONNXRUNTIME_LIB")
        && !value.is_empty()
    {
        let path = PathBuf::from(value);
        if path.is_file() {
            return Ok(path);
        }
        bail!("ISOCAST_ONNXRUNTIME_LIB does not exist: {}", path.display());
    }
    let names: &[&str] = if cfg!(target_os = "macos") {
        &["libonnxruntime.dylib", "libonnxruntime.1.32.0.dylib"]
    } else if cfg!(target_os = "windows") {
        &["onnxruntime.dll"]
    } else {
        &["libonnxruntime.so"]
    };
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        dirs.push(dir.join("Frameworks"));
        dirs.push(dir.join("lib"));
        dirs.push(dir.to_path_buf());
    }
    if let Ok(root) = std::env::var("ISOCAST_CACHE_DIR")
        && !root.is_empty()
    {
        let root = PathBuf::from(root);
        dirs.push(root.join("onnxruntime"));
        dirs.push(root.join("lib"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(&home).join(".cache/isocast/onnxruntime"));
        dirs.push(PathBuf::from(&home).join(".local/lib/isocast"));
    }
    dirs.push(PathBuf::from("/opt/homebrew/lib"));
    dirs.push(PathBuf::from("/usr/local/lib"));
    dirs.push(PathBuf::from("/usr/lib"));
    for dir in dirs {
        for name in names {
            let path = dir.join(name);
            if path.is_file() {
                return Ok(path);
            }
        }
    }
    bail!("ONNX Runtime library not found; set ISOCAST_ONNXRUNTIME_LIB or install libonnxruntime")
}

/// A loaded ONNX Runtime session. Calls are serialized by an internal lock.
pub struct OrtSession {
    raw: *mut c_void,
    inner: parking_lot::Mutex<()>,
}

// The session is only called under the lock.
unsafe impl Send for OrtSession {}
unsafe impl Sync for OrtSession {}

impl OrtSession {
    pub fn open(model: &Path, threads: usize) -> Result<Self> {
        let library = find_onnxruntime()?;
        Self::open_with_library(&library, model, threads)
    }

    pub fn open_with_library(library: &Path, model: &Path, threads: usize) -> Result<Self> {
        let library = CString::new(library.to_string_lossy().as_bytes())
            .map_err(|_| anyhow!("library path contains NUL"))?;
        let model = CString::new(model.to_string_lossy().as_bytes())
            .map_err(|_| anyhow!("model path contains NUL"))?;
        let mut error: *mut c_char = std::ptr::null_mut();
        let raw = unsafe {
            isocast_ort_open(
                library.as_ptr(),
                model.as_ptr(),
                threads as c_int,
                &mut error,
            )
        };
        if raw.is_null() {
            bail!("ONNX Runtime session failed: {}", take_error(error));
        }
        Ok(Self {
            raw,
            inner: parking_lot::Mutex::new(()),
        })
    }

    pub fn run(&self, inputs: &[(&str, OrtInput)], output_name: &str) -> Result<OrtOutput> {
        let _guard = self.inner.lock();
        let names: Vec<CString> = inputs
            .iter()
            .map(|(name, _)| CString::new(*name).map_err(|_| anyhow!("input name contains NUL")))
            .collect::<Result<_>>()?;
        let name_ptrs: Vec<*const c_char> = names.iter().map(|n| n.as_ptr()).collect();
        let mut types = Vec::new();
        let mut ranks = Vec::new();
        let mut shapes_flat = Vec::new();
        let mut data_ptrs: Vec<*const c_void> = Vec::new();
        let mut byte_lens = Vec::new();
        // Keep owned tensor buffers alive until the call returns.
        enum Buffer {
            F32(Vec<f32>),
            I32(Vec<i32>),
            I64(Vec<i64>),
        }
        let mut buffers = Vec::new();
        for (_, input) in inputs {
            match input {
                OrtInput::F32 { shape, data } => {
                    types.push(TYPE_FLOAT);
                    ranks.push(shape.len() as c_int);
                    shapes_flat.extend_from_slice(&shape[..]);
                    shapes_flat.resize(ranks.len() * 8, 0);
                    byte_lens.push(data.len() * 4);
                    data_ptrs.push(std::ptr::null());
                    buffers.push(Buffer::F32(data.clone()));
                }
                OrtInput::I32 { shape, data } => {
                    types.push(TYPE_INT32);
                    ranks.push(shape.len() as c_int);
                    shapes_flat.extend_from_slice(&shape[..]);
                    shapes_flat.resize(ranks.len() * 8, 0);
                    byte_lens.push(data.len() * 4);
                    data_ptrs.push(std::ptr::null());
                    buffers.push(Buffer::I32(data.clone()));
                }
                OrtInput::I64 { shape, data } => {
                    types.push(TYPE_INT64);
                    ranks.push(shape.len() as c_int);
                    shapes_flat.extend_from_slice(&shape[..]);
                    shapes_flat.resize(ranks.len() * 8, 0);
                    byte_lens.push(data.len() * 8);
                    data_ptrs.push(std::ptr::null());
                    buffers.push(Buffer::I64(data.clone()));
                }
            }
        }
        for (i, buffer) in buffers.iter().enumerate() {
            data_ptrs[i] = match buffer {
                Buffer::F32(data) => data.as_ptr() as *const c_void,
                Buffer::I32(data) => data.as_ptr() as *const c_void,
                Buffer::I64(data) => data.as_ptr() as *const c_void,
            };
        }
        let output_name =
            CString::new(output_name).map_err(|_| anyhow!("output name contains NUL"))?;
        let mut out_type: c_int = 0;
        let mut out_rank: c_int = 0;
        let mut out_shape = [0i64; 8];
        let mut out_data: *mut c_void = std::ptr::null_mut();
        let mut out_bytes: usize = 0;
        let mut error: *mut c_char = std::ptr::null_mut();
        let ok = unsafe {
            isocast_ort_run(
                self.raw,
                inputs.len() as c_int,
                name_ptrs.as_ptr(),
                types.as_ptr(),
                ranks.as_ptr(),
                shapes_flat.as_ptr(),
                data_ptrs.as_ptr(),
                byte_lens.as_ptr(),
                output_name.as_ptr(),
                &mut out_type,
                &mut out_rank,
                out_shape.as_mut_ptr(),
                &mut out_data,
                &mut out_bytes,
                &mut error,
            )
        };
        if ok == 0 {
            bail!("ONNX Runtime run failed: {}", take_error(error));
        }
        let bytes = unsafe {
            let slice = std::slice::from_raw_parts(out_data as *const u8, out_bytes);
            let vec = slice.to_vec();
            isocast_ort_free(out_data);
            vec
        };
        Ok(OrtOutput {
            shape: out_shape[..out_rank.max(0) as usize].to_vec(),
            kind: out_type,
            bytes,
        })
    }

    /// Run a session and return several named outputs in order.
    pub fn run_many(
        &self,
        inputs: &[(&str, OrtInput)],
        output_names: &[&str],
    ) -> Result<Vec<OrtOutput>> {
        let _guard = self.inner.lock();
        let names: Vec<CString> = inputs
            .iter()
            .map(|(name, _)| CString::new(*name).map_err(|_| anyhow!("input name contains NUL")))
            .collect::<Result<_>>()?;
        let name_ptrs: Vec<*const c_char> = names.iter().map(|n| n.as_ptr()).collect();
        let mut types = Vec::new();
        let mut ranks = Vec::new();
        let mut shapes_flat = Vec::new();
        let mut data_ptrs: Vec<*const c_void> = Vec::new();
        let mut byte_lens = Vec::new();
        enum Buffer {
            F32(Vec<f32>),
            I32(Vec<i32>),
            I64(Vec<i64>),
        }
        let mut buffers = Vec::new();
        for (_, input) in inputs {
            match input {
                OrtInput::F32 { shape, data } => {
                    types.push(TYPE_FLOAT);
                    ranks.push(shape.len() as c_int);
                    shapes_flat.extend_from_slice(&shape[..]);
                    shapes_flat.resize(ranks.len() * 8, 0);
                    byte_lens.push(data.len() * 4);
                    data_ptrs.push(std::ptr::null());
                    buffers.push(Buffer::F32(data.clone()));
                }
                OrtInput::I32 { shape, data } => {
                    types.push(TYPE_INT32);
                    ranks.push(shape.len() as c_int);
                    shapes_flat.extend_from_slice(&shape[..]);
                    shapes_flat.resize(ranks.len() * 8, 0);
                    byte_lens.push(data.len() * 4);
                    data_ptrs.push(std::ptr::null());
                    buffers.push(Buffer::I32(data.clone()));
                }
                OrtInput::I64 { shape, data } => {
                    types.push(TYPE_INT64);
                    ranks.push(shape.len() as c_int);
                    shapes_flat.extend_from_slice(&shape[..]);
                    shapes_flat.resize(ranks.len() * 8, 0);
                    byte_lens.push(data.len() * 8);
                    data_ptrs.push(std::ptr::null());
                    buffers.push(Buffer::I64(data.clone()));
                }
            }
        }
        for (i, buffer) in buffers.iter().enumerate() {
            data_ptrs[i] = match buffer {
                Buffer::F32(data) => data.as_ptr() as *const c_void,
                Buffer::I32(data) => data.as_ptr() as *const c_void,
                Buffer::I64(data) => data.as_ptr() as *const c_void,
            };
        }
        let outputs: Vec<CString> = output_names
            .iter()
            .map(|name| CString::new(*name).map_err(|_| anyhow!("output name contains NUL")))
            .collect::<Result<_>>()?;
        let output_ptrs: Vec<*const c_char> = outputs.iter().map(|n| n.as_ptr()).collect();
        let n_outputs = outputs.len();
        let mut out_types = vec![0i32; n_outputs];
        let mut out_ranks = vec![0i32; n_outputs];
        let mut out_shapes = vec![0i64; n_outputs * 8];
        let mut out_datas = vec![std::ptr::null_mut::<c_void>(); n_outputs];
        let mut out_bytes = vec![0usize; n_outputs];
        let mut error: *mut c_char = std::ptr::null_mut();
        let ok = unsafe {
            isocast_ort_run_many(
                self.raw,
                inputs.len() as c_int,
                name_ptrs.as_ptr(),
                types.as_ptr(),
                ranks.as_ptr(),
                shapes_flat.as_ptr(),
                data_ptrs.as_ptr(),
                byte_lens.as_ptr(),
                n_outputs as c_int,
                output_ptrs.as_ptr(),
                out_types.as_mut_ptr(),
                out_ranks.as_mut_ptr(),
                out_shapes.as_mut_ptr(),
                out_datas.as_mut_ptr(),
                out_bytes.as_mut_ptr(),
                &mut error,
            )
        };
        if ok == 0 {
            bail!("ONNX Runtime run failed: {}", take_error(error));
        }
        let mut result = Vec::with_capacity(n_outputs);
        for i in 0..n_outputs {
            let bytes = unsafe {
                let slice = std::slice::from_raw_parts(out_datas[i] as *const u8, out_bytes[i]);
                let vec = slice.to_vec();
                isocast_ort_free(out_datas[i]);
                vec
            };
            let rank = out_ranks[i].max(0) as usize;
            result.push(OrtOutput {
                shape: out_shapes[i * 8..i * 8 + rank].to_vec(),
                kind: out_types[i],
                bytes,
            });
        }
        Ok(result)
    }
}

impl Drop for OrtSession {
    fn drop(&mut self) {
        unsafe { isocast_ort_close(self.raw) };
    }
}

/// Helper to check the library loads and reports a version, for diagnostics.
pub fn probe_library() -> Result<PathBuf> {
    find_onnxruntime().context("ONNX Runtime discovery failed")
}
