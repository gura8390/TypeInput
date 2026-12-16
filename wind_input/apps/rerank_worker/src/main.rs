//! 独立外置 Transformer 整句重排 Worker 进程（`wind_rerank_worker.exe`）。
//!
//! 通信协议：stdin / stdout 行分隔 JSON（NDJSON）。
//! 生命周期：按需加载 GGUF 模型，空闲超过 `--idle-secs`（默认 120 秒）自动释放并退出。

mod llama_scorer;

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::llama_scorer::LlamaScorer;

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Warmup {
        #[serde(default)]
        req_id: u64,
    },
    Rerank {
        #[serde(default)]
        req_id: u64,
        #[allow(dead_code)]
        #[serde(default)]
        pinyin_syllables: Vec<String>,
        candidates: Vec<String>,
        #[serde(default)]
        left_context: String,
    },
    Status {
        #[serde(default)]
        req_id: u64,
    },
    Shutdown {
        #[serde(default)]
        req_id: u64,
    },
}

#[derive(Debug, Serialize)]
struct Response {
    req_id: u64,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    ready: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    best_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scores: Option<Vec<f32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    elapsed_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

struct CliArgs {
    dll_dir: PathBuf,
    model_path: PathBuf,
    idle_secs: u64,
    threads: i32,
}

fn parse_args() -> CliArgs {
    let mut dll_dir = PathBuf::from("runtime/llama");
    let mut model_path = PathBuf::from("models/qwen2.5-0.5b-instruct-q4_k_m.gguf");
    let mut idle_secs: u64 = 120;
    let mut threads: i32 = std::thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(4, 8) as i32)
        .unwrap_or(6);

    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--dll-dir" if i + 1 < args.len() => {
                dll_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--model" if i + 1 < args.len() => {
                model_path = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--idle-secs" if i + 1 < args.len() => {
                idle_secs = args[i + 1].parse().unwrap_or(120).max(5);
                i += 2;
            }
            "--threads" if i + 1 < args.len() => {
                threads = args[i + 1].parse().unwrap_or(threads).clamp(1, 32);
                i += 2;
            }
            _ => i += 1,
        }
    }

    CliArgs {
        dll_dir,
        model_path,
        idle_secs,
        threads,
    }
}

fn write_resp(out: &mut impl Write, resp: &Response) {
    if let Ok(line) = serde_json::to_string(resp) {
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }
}

fn main() {
    let cfg = parse_args();
    let (tx, rx) = mpsc::sync_channel::<String>(16);

    // 独立线程读 stdin，主线程按 idle_secs 超时自动退出（零轮询）。
    std::thread::Builder::new()
        .name("worker-stdin".into())
        .spawn(move || {
            let stdin = std::io::stdin();
            let mut reader = BufReader::new(stdin.lock());
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() && tx.send(trimmed.to_string()).is_err() {
                            break;
                        }
                    }
                }
            }
        })
        .ok();

    let stdout = std::io::stdout();
    let mut out = stdout.lock();

    // 启动问候帧，通知父进程管道连通
    write_resp(
        &mut out,
        &Response {
            req_id: 0,
            ok: true,
            ready: Some(false),
            best_index: None,
            scores: None,
            elapsed_ms: None,
            error: None,
        },
    );

    let mut scorer: Option<LlamaScorer> = None;
    let idle_timeout = Duration::from_secs(cfg.idle_secs);

    loop {
        match rx.recv_timeout(idle_timeout) {
            Ok(line) => {
                let req: Request = match serde_json::from_str(&line) {
                    Ok(r) => r,
                    Err(e) => {
                        write_resp(
                            &mut out,
                            &Response {
                                req_id: 0,
                                ok: false,
                                ready: Some(scorer.is_some()),
                                best_index: None,
                                scores: None,
                                elapsed_ms: None,
                                error: Some(format!("无效请求 JSON: {e}")),
                            },
                        );
                        continue;
                    }
                };

                match req {
                    Request::Warmup { req_id } => {
                        let t0 = Instant::now();
                        if scorer.is_none() {
                            match LlamaScorer::load(&cfg.dll_dir, &cfg.model_path, cfg.threads) {
                                Ok(s) => scorer = Some(s),
                                Err(e) => {
                                    write_resp(
                                        &mut out,
                                        &Response {
                                            req_id,
                                            ok: false,
                                            ready: Some(false),
                                            best_index: None,
                                            scores: None,
                                            elapsed_ms: Some(t0.elapsed().as_secs_f64() * 1000.0),
                                            error: Some(format!("{e:#}")),
                                        },
                                    );
                                    continue;
                                }
                            }
                        }
                        write_resp(
                            &mut out,
                            &Response {
                                req_id,
                                ok: true,
                                ready: Some(true),
                                best_index: None,
                                scores: None,
                                elapsed_ms: Some(t0.elapsed().as_secs_f64() * 1000.0),
                                error: None,
                            },
                        );
                    }
                    Request::Status { req_id } => {
                        write_resp(
                            &mut out,
                            &Response {
                                req_id,
                                ok: true,
                                ready: Some(scorer.is_some()),
                                best_index: None,
                                scores: None,
                                elapsed_ms: None,
                                error: None,
                            },
                        );
                    }
                    Request::Rerank {
                        req_id,
                        pinyin_syllables: _,
                        candidates,
                        left_context,
                    } => {
                        let t0 = Instant::now();
                        if scorer.is_none() {
                            match LlamaScorer::load(&cfg.dll_dir, &cfg.model_path, cfg.threads) {
                                Ok(s) => scorer = Some(s),
                                Err(e) => {
                                    write_resp(
                                        &mut out,
                                        &Response {
                                            req_id,
                                            ok: false,
                                            ready: Some(false),
                                            best_index: None,
                                            scores: None,
                                            elapsed_ms: Some(t0.elapsed().as_secs_f64() * 1000.0),
                                            error: Some(format!("{e:#}")),
                                        },
                                    );
                                    continue;
                                }
                            }
                        }
                        let Some(s) = scorer.as_ref() else {
                            continue;
                        };
                        match s.score_candidates(&left_context, &candidates) {
                            Ok((best_index, scores)) => {
                                write_resp(
                                    &mut out,
                                    &Response {
                                        req_id,
                                        ok: true,
                                        ready: Some(true),
                                        best_index: Some(best_index),
                                        scores: Some(scores),
                                        elapsed_ms: Some(t0.elapsed().as_secs_f64() * 1000.0),
                                        error: None,
                                    },
                                );
                            }
                            Err(e) => {
                                write_resp(
                                    &mut out,
                                    &Response {
                                        req_id,
                                        ok: false,
                                        ready: Some(true),
                                        best_index: None,
                                        scores: None,
                                        elapsed_ms: Some(t0.elapsed().as_secs_f64() * 1000.0),
                                        error: Some(format!("{e:#}")),
                                    },
                                );
                            }
                        }
                    }
                    Request::Shutdown { req_id } => {
                        drop(scorer.take());
                        write_resp(
                            &mut out,
                            &Response {
                                req_id,
                                ok: true,
                                ready: Some(false),
                                best_index: None,
                                scores: None,
                                elapsed_ms: None,
                                error: None,
                            },
                        );
                        break;
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                // 闲置超时或父进程断开：主动卸载模型并退出，彻底释放内存。
                drop(scorer.take());
                break;
            }
        }
    }
}
