//! 动态加载 VoiceInput 兼容的 llama.dll (b9090 ABI)，纯 CPU 计算候选句条件对数概率（Logprobs）。
//! 不做自回归生成，只对已有候选做 Logprobs 打分；仅使用 CPU。

use anyhow::{Context, Result, bail, ensure};
use libloading::Library;
use std::ffi::{CString, c_char, c_void};
use std::path::Path;
use std::ptr;

type Handle = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct ModelParams {
    devices: *mut Handle,
    tensor_buft_overrides: *mut Handle,
    n_gpu_layers: i32,
    split_mode: i32,
    main_gpu: i32,
    tensor_split: *mut f32,
    progress_callback: *mut c_void,
    progress_callback_user_data: Handle,
    kv_overrides: *mut Handle,
    vocab_only: bool,
    use_mmap: bool,
    use_direct_io: bool,
    use_mlock: bool,
    check_tensors: bool,
    use_extra_bufts: bool,
    no_host: bool,
    no_alloc: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ContextParams {
    n_ctx: u32,
    n_batch: u32,
    n_ubatch: u32,
    n_seq_max: u32,
    n_threads: i32,
    n_threads_batch: i32,
    rope_scaling_type: i32,
    pooling_type: i32,
    attention_type: i32,
    flash_attn_type: i32,
    rope_freq_base: f32,
    rope_freq_scale: f32,
    yarn_ext_factor: f32,
    yarn_attn_factor: f32,
    yarn_beta_fast: f32,
    yarn_beta_slow: f32,
    yarn_orig_ctx: u32,
    defrag_thold: f32,
    cb_eval: Handle,
    cb_eval_user_data: Handle,
    type_k: i32,
    type_v: i32,
    abort_callback: Handle,
    abort_callback_data: Handle,
    embeddings: bool,
    offload_kqv: bool,
    no_perf: bool,
    op_offload: bool,
    swa_full: bool,
    kv_unified: bool,
    samplers: *mut Handle,
    n_samplers: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Batch {
    n_tokens: i32,
    token: *mut i32,
    embd: *mut f32,
    pos: *mut i32,
    n_seq_id: *mut i32,
    seq_id: *mut *mut i32,
    logits: *mut i8,
}

struct LlamaApi {
    _llama: Library,
    _ggml: Library,
    _base: Library,
    _omp: Library,
    llama_backend_init: unsafe extern "C" fn(),
    llama_model_default_params: unsafe extern "C" fn() -> ModelParams,
    llama_model_load_from_file: unsafe extern "C" fn(*const c_char, ModelParams) -> Handle,
    llama_model_free: unsafe extern "C" fn(Handle),
    llama_model_get_vocab: unsafe extern "C" fn(Handle) -> Handle,
    llama_vocab_n_tokens: unsafe extern "C" fn(Handle) -> i32,
    llama_tokenize:
        unsafe extern "C" fn(Handle, *const c_char, i32, *mut i32, i32, bool, bool) -> i32,
    llama_context_default_params: unsafe extern "C" fn() -> ContextParams,
    llama_init_from_model: unsafe extern "C" fn(Handle, ContextParams) -> Handle,
    llama_free: unsafe extern "C" fn(Handle),
    llama_get_memory: unsafe extern "C" fn(Handle) -> Handle,
    llama_memory_clear: unsafe extern "C" fn(Handle, bool),
    llama_memory_seq_rm: Option<unsafe extern "C" fn(Handle, i32, i32, i32) -> bool>,
    llama_decode: unsafe extern "C" fn(Handle, Batch) -> i32,
    llama_get_logits_ith: unsafe extern "C" fn(Handle, i32) -> *const f32,
}

#[cfg(windows)]
unsafe fn load_dll(path: &Path) -> Result<Library> {
    Ok(
        unsafe { libloading::os::windows::Library::load_with_flags(path, 0x0000_0008) }
            .with_context(|| format!("加载原生库失败: {}", path.display()))?
            .into(),
    )
}

#[cfg(not(windows))]
unsafe fn load_dll(path: &Path) -> Result<Library> {
    unsafe { Library::new(path) }.with_context(|| format!("加载原生库失败: {}", path.display()))
}

fn path_cstring(path: &Path) -> Result<CString> {
    let raw = path.to_str().context("路径包含非 UTF-8 字符")?;
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    Ok(CString::new(raw.replace('\\', "/"))?)
}

impl LlamaApi {
    unsafe fn load(dir: &Path) -> Result<Self> {
        let base = unsafe { load_dll(&dir.join("ggml-base.dll"))? };
        let ggml = unsafe { load_dll(&dir.join("ggml.dll"))? };
        let omp = unsafe { load_dll(&dir.join("libomp140.x86_64.dll"))? };
        let llama = unsafe { load_dll(&dir.join("llama.dll"))? };

        let load_all = unsafe {
            *ggml
                .get::<unsafe extern "C" fn(*const c_char)>(b"ggml_backend_load_all_from_path\0")
                .context("缺少 ggml_backend_load_all_from_path")?
        };
        let dir_c = path_cstring(dir)?;
        unsafe { load_all(dir_c.as_ptr()) };

        let api = Self {
            llama_backend_init: unsafe { *llama.get(b"llama_backend_init\0")? },
            llama_model_default_params: unsafe { *llama.get(b"llama_model_default_params\0")? },
            llama_model_load_from_file: unsafe { *llama.get(b"llama_model_load_from_file\0")? },
            llama_model_free: unsafe { *llama.get(b"llama_model_free\0")? },
            llama_model_get_vocab: unsafe { *llama.get(b"llama_model_get_vocab\0")? },
            llama_vocab_n_tokens: unsafe { *llama.get(b"llama_vocab_n_tokens\0")? },
            llama_tokenize: unsafe { *llama.get(b"llama_tokenize\0")? },
            llama_context_default_params: unsafe { *llama.get(b"llama_context_default_params\0")? },
            llama_init_from_model: unsafe { *llama.get(b"llama_init_from_model\0")? },
            llama_free: unsafe { *llama.get(b"llama_free\0")? },
            llama_get_memory: unsafe { *llama.get(b"llama_get_memory\0")? },
            llama_memory_clear: unsafe { *llama.get(b"llama_memory_clear\0")? },
            llama_memory_seq_rm: unsafe {
                llama
                    .get::<unsafe extern "C" fn(Handle, i32, i32, i32) -> bool>(
                        b"llama_memory_seq_rm\0",
                    )
                    .ok()
                    .map(|s| *s)
            },
            llama_decode: unsafe { *llama.get(b"llama_decode\0")? },
            llama_get_logits_ith: unsafe { *llama.get(b"llama_get_logits_ith\0")? },
            _llama: llama,
            _ggml: ggml,
            _base: base,
            _omp: omp,
        };
        unsafe { (api.llama_backend_init)() };
        Ok(api)
    }
}

pub struct LlamaScorer {
    api: LlamaApi,
    model: Handle,
    vocab: Handle,
    ctx: Handle,
    n_vocab: usize,
    n_ctx: usize,
}

impl Drop for LlamaScorer {
    fn drop(&mut self) {
        unsafe {
            if !self.ctx.is_null() {
                (self.api.llama_free)(self.ctx);
            }
            if !self.model.is_null() {
                (self.api.llama_model_free)(self.model);
            }
        }
    }
}

impl LlamaScorer {
    pub fn load(dll_dir: &Path, model_path: &Path, threads: i32) -> Result<Self> {
        ensure!(
            dll_dir.is_dir(),
            "llama 运行库目录不存在: {}",
            dll_dir.display()
        );
        ensure!(
            model_path.is_file(),
            "GGUF 模型文件不存在: {}",
            model_path.display()
        );

        let api = unsafe { LlamaApi::load(dll_dir)? };

        let mut mparams = unsafe { (api.llama_model_default_params)() };
        // 强制纯 CPU 推理：绝不唤醒独显、不争抢显存。
        mparams.n_gpu_layers = 0;
        let mut cpu_only = [ptr::null_mut(), ptr::null_mut()];
        mparams.devices = cpu_only.as_mut_ptr();
        mparams.use_mmap = true;
        mparams.use_mlock = false;

        let model_c = path_cstring(model_path)?;
        let model = unsafe { (api.llama_model_load_from_file)(model_c.as_ptr(), mparams) };
        if model.is_null() {
            bail!("加载 GGUF 模型失败: {}", model_path.display());
        }

        let vocab = unsafe { (api.llama_model_get_vocab)(model) };
        let n_vocab = unsafe { (api.llama_vocab_n_tokens)(vocab) };
        ensure!(n_vocab > 0, "词表大小异常: {n_vocab}");

        let n_ctx: u32 = 192;
        let mut cparams = unsafe { (api.llama_context_default_params)() };
        cparams.n_ctx = n_ctx;
        cparams.n_batch = 64;
        cparams.n_ubatch = 64;
        cparams.n_seq_max = 1;
        cparams.n_threads = threads;
        cparams.n_threads_batch = threads;
        cparams.no_perf = true;
        cparams.offload_kqv = false;
        cparams.op_offload = false;

        let ctx = unsafe { (api.llama_init_from_model)(model, cparams) };
        if ctx.is_null() {
            unsafe { (api.llama_model_free)(model) };
            bail!("创建 llama 推理上下文失败");
        }

        Ok(Self {
            api,
            model,
            vocab,
            ctx,
            n_vocab: n_vocab as usize,
            n_ctx: n_ctx as usize,
        })
    }

    fn tokenize(&self, text: &str, add_special: bool) -> Result<Vec<i32>> {
        let bytes = text.as_bytes();
        let cap = (bytes.len() + 16) as i32;
        let mut buf = vec![0i32; cap as usize];
        let n = unsafe {
            (self.api.llama_tokenize)(
                self.vocab,
                bytes.as_ptr() as *const c_char,
                bytes.len() as i32,
                buf.as_mut_ptr(),
                cap,
                add_special,
                false,
            )
        };
        if n < 0 {
            let need = (-n) as usize;
            buf.resize(need, 0);
            let n2 = unsafe {
                (self.api.llama_tokenize)(
                    self.vocab,
                    bytes.as_ptr() as *const c_char,
                    bytes.len() as i32,
                    buf.as_mut_ptr(),
                    need as i32,
                    add_special,
                    false,
                )
            };
            ensure!(n2 >= 0, "tokenize 失败: {n2}");
            buf.truncate(n2 as usize);
        } else {
            buf.truncate(n as usize);
        }
        Ok(buf)
    }

    fn decode_chunk(&self, tokens: &[i32], start_pos: i32, all_logits: bool) -> Result<()> {
        if tokens.is_empty() {
            return Ok(());
        }
        let n = tokens.len();
        let mut tok_buf = tokens.to_vec();
        let mut pos_buf: Vec<i32> = (0..n).map(|i| start_pos + i as i32).collect();
        let mut n_seq_id = vec![1i32; n];
        let mut seq_id_val = 0i32;
        let mut seq_ptrs = vec![&mut seq_id_val as *mut i32; n];
        let mut logits = vec![if all_logits { 1i8 } else { 0i8 }; n];
        if !all_logits {
            logits[n - 1] = 1;
        }

        let batch = Batch {
            n_tokens: n as i32,
            token: tok_buf.as_mut_ptr(),
            embd: ptr::null_mut(),
            pos: pos_buf.as_mut_ptr(),
            n_seq_id: n_seq_id.as_mut_ptr(),
            seq_id: seq_ptrs.as_mut_ptr(),
            logits: logits.as_mut_ptr(),
        };

        let rc = unsafe { (self.api.llama_decode)(self.ctx, batch) };
        ensure!(rc == 0, "llama_decode 返回错误码 {rc}");
        Ok(())
    }

    fn token_logprob_at(&self, batch_idx: i32, target_token: i32) -> Result<f32> {
        ensure!(
            target_token >= 0 && (target_token as usize) < self.n_vocab,
            "token id 越界: {target_token}"
        );
        let ptr = unsafe { (self.api.llama_get_logits_ith)(self.ctx, batch_idx) };
        ensure!(
            !ptr.is_null(),
            "llama_get_logits_ith({batch_idx}) 返回空指针"
        );
        let logits = unsafe { std::slice::from_raw_parts(ptr, self.n_vocab) };
        Ok(log_softmax_at(logits, target_token as usize))
    }

    /// 对多个候选句计算平均每 token 条件对数概率（越高越通顺自然）。
    /// 自动复用共享前缀 `left_context` 的 KV-Cache。
    pub fn score_candidates(
        &self,
        left_context: &str,
        candidates: &[String],
    ) -> Result<(usize, Vec<f32>)> {
        ensure!(!candidates.is_empty(), "候选列表为空");
        if candidates.len() == 1 {
            return Ok((0, vec![0.0]));
        }

        let prefix_text = if left_context.trim().is_empty() {
            "。"
        } else {
            left_context
        };
        let mut prefix_tokens = self.tokenize(prefix_text, true)?;
        if prefix_tokens.is_empty() {
            prefix_tokens = self.tokenize("，", true)?;
        }
        // 截断过长前缀，留足空间给候选句（且单块不超过 n_batch=64）
        let max_prefix = 48usize;
        if prefix_tokens.len() > max_prefix {
            prefix_tokens = prefix_tokens[prefix_tokens.len() - max_prefix..].to_vec();
        }
        let prefix_len = prefix_tokens.len() as i32;

        let mem = unsafe { (self.api.llama_get_memory)(self.ctx) };
        unsafe { (self.api.llama_memory_clear)(mem, true) };

        // 1. Prefill 共享前缀，保存最后一位 logits（用于评估每个候选句第 1 个 token）
        self.decode_chunk(&prefix_tokens, 0, false)?;
        let prefix_logits_ptr =
            unsafe { (self.api.llama_get_logits_ith)(self.ctx, prefix_len - 1) };
        ensure!(!prefix_logits_ptr.is_null(), "前缀 logits 为空");
        let prefix_logits: Vec<f32> =
            unsafe { std::slice::from_raw_parts(prefix_logits_ptr, self.n_vocab) }.to_vec();

        let mut scores = Vec::with_capacity(candidates.len());
        let mut best_idx = 0usize;
        let mut best_score = f32::NEG_INFINITY;

        for (idx, cand) in candidates.iter().enumerate() {
            if idx > 0 {
                let trimmed = self
                    .api
                    .llama_memory_seq_rm
                    .map(|f| unsafe { f(mem, 0, prefix_len, -1) })
                    .unwrap_or(false);
                if !trimmed {
                    unsafe { (self.api.llama_memory_clear)(mem, true) };
                    self.decode_chunk(&prefix_tokens, 0, false)?;
                }
            }

            let cand_tokens = self.tokenize(cand, false)?;
            if cand_tokens.is_empty() {
                scores.push(-100.0);
                continue;
            }
            let max_cand = self.n_ctx.saturating_sub(prefix_len as usize).min(64);
            let cand_slice = &cand_tokens[..cand_tokens.len().min(max_cand)];

            // 第一个 token 的条件概率来自共享前缀末位 logits
            let mut total_lp = log_softmax_at(&prefix_logits, cand_slice[0] as usize);

            // 后续 token 一次 batch prefill 全部算出 logits
            if cand_slice.len() > 1 {
                let feed = &cand_slice[..cand_slice.len() - 1];
                self.decode_chunk(feed, prefix_len, true)?;
                for j in 0..feed.len() {
                    total_lp += self.token_logprob_at(j as i32, cand_slice[j + 1])?;
                }
            }

            let avg_lp = total_lp / (cand_slice.len() as f32);
            scores.push(avg_lp);
            if avg_lp > best_score {
                best_score = avg_lp;
                best_idx = idx;
            }
        }

        Ok((best_idx, scores))
    }
}

fn log_softmax_at(logits: &[f32], target: usize) -> f32 {
    let mut max_v = f32::NEG_INFINITY;
    for &v in logits {
        if v > max_v {
            max_v = v;
        }
    }
    let mut sum_exp = 0.0f64;
    for &v in logits {
        sum_exp += ((v - max_v) as f64).exp();
    }
    (logits[target] - max_v) - (sum_exp.ln() as f32)
}
