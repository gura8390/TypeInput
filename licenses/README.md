# TypeInput 随包许可证副本

本目录随安装包与便携包分发，供核对第三方许可证原文：

| 文件 | 对应组件 | 许可证 | 来源 |
| --- | --- | --- | --- |
| `Qwen2.5-0.5B-Instruct-LICENSE.txt` | `qwen2.5-0.5b-instruct-q4_k_m.gguf` 整句重排模型 | Apache-2.0 | [Qwen2.5-0.5B-Instruct-GGUF](https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF) |
| `llama.cpp-LICENSE.txt` | `runtime/llama/*.dll` 推理运行库（b9090 ABI） | MIT | [llama.cpp](https://github.com/ggml-org/llama.cpp) |
| `rime-frost-LICENSE.txt` | 白霜拼音词库源数据及其派生词库 | GPL-3.0 | [rime-frost](https://github.com/gaboolic/rime-frost) |

模型文件可采用 `scripts/fetch-model.ps1` 按 SHA-256 按需获取；轻量包不包含模型文件本身。
TypeInput 自身适用仓库根目录的 `LICENSE`（GPL-3.0-or-later）。
