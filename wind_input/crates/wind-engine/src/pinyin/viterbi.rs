// Portions derived from librime, Copyright (c) 2014 RIME Developers, BSD-3-Clause (see NOTICE.md).
//! Viterbi 解码：用动态规划在词图上找最优词序列。

/// Viterbi 解码结果
#[derive(Debug, Clone)]
pub struct ViterbiResult {
    pub words: Vec<String>,
    pub log_prob: f64,
    /// 路径上只算节点自身的分（各节点 `log_prob` 之和）。保留字段以兼容调用方，恒等于
    /// [`Self::log_prob`]。
    pub lexical_log_prob: f64,
    /// 最优路径实际采用的音节边界（全输入空间的起始位 bitmask）。
    ///
    /// 多路径切分下整句按哪种切法拼出只有解码器知道（`xianjiaotongdaxue` 实走 `xi|an|…`），
    /// 不能拿 `maximum_match` 的切分代替。供整句候选回填 `Candidate::boundary`，双拼校验与
    /// 用户造词都依赖它。
    ///
    /// 0 = 无可用信息（解码失败 / 输入超 64 字节，超出 bitmask 表达范围）。
    pub boundary: u64,
    /// 路径上至少一个节点带规范码（`WordNode::canon`）时，按路径顺序列出各节点；
    /// 全部精确命中时为 `None`，不做任何分配。供 [`Self::learn_code`] 拼造词码。
    pub pieces: Option<Vec<SentencePiece>>,
}

/// 整句路径上的一个节点，供拼造词码（见 [`ViterbiResult::learn_code`]）。
#[derive(Debug, Clone, PartialEq)]
pub struct SentencePiece {
    /// 所打码上的字节跨度
    pub start: usize,
    pub end: usize,
    /// 节点在所打码坐标下的音节边界（相对 `start`）
    pub syl_mask: u64,
    /// 同 `WordNode::canon`
    pub canon: Option<(String, u64)>,
    /// 同 `WordNode::aux`
    pub aux: u8,
}

impl ViterbiResult {
    /// 整句的造词码：各节点规范码按路径顺序拼接，边界按累积的规范码长度平移后合并。
    /// 精确节点取所打码 `input[start..end]` 那一段与它自己的 `syl_mask`。
    ///
    /// 全精确（`pieces == None`）返回 `None`：造词码与整句候选的 `code` / `boundary` 相同，
    /// 语义同 `Candidate::meta.learn_code` 的 `None`。拼出的码超 64 字节、或任一段边界缺失时，
    /// 边界整体置 0（与协调层 `learn_phrase_on_commit` 拼多段时的口径一致：半截边界比没有更糟）。
    ///
    /// `input` 必须是建图所用的那串（step 2 的 `completed`、2b 的整串、2c 含残码的整串）。
    pub fn learn_code(&self, input: &str) -> Option<(String, u64)> {
        let pieces = self.pieces.as_ref()?;
        // 传错串（如 2c 该传含残码的整串却传了 `completed`）时，下面的 `input.get(..)?` 会
        // 静默返回 None、整句不带造词码——在测试里就让它响。
        debug_assert!(
            pieces.last().is_none_or(|p| p.end <= input.len()),
            "learn_code 的 input（{} 字节）短于路径终点 {:?}",
            input.len(),
            pieces.last().map(|p| p.end)
        );
        let mut code = String::new();
        let mut boundary = 0u64;
        let mut boundary_ok = true;
        for piece in pieces {
            let (c, b) = match &piece.canon {
                Some((c, b)) => (c.as_str(), *b),
                None => (input.get(piece.start..piece.end)?, piece.syl_mask),
            };
            if b == 0 || code.len() + c.len() > 64 {
                boundary_ok = false;
            } else {
                boundary |= b << code.len();
            }
            code.push_str(c);
        }
        Some((code, if boundary_ok { boundary } else { 0 }))
    }
}

/// 词节点（用于构建 lattice）
#[derive(Debug, Clone)]
pub struct WordNode {
    pub start: usize,
    pub end: usize,
    pub word: String,
    /// 本节点所采用切分的音节起始位 bitmask，相对 `start`（见 `LatticeNode::syl_mask`）
    pub syl_mask: u64,
    pub log_prob: f64,
    /// 造词用规范码，见 `LatticeNode::canon`。`None` = 所打码那段本身。
    pub canon: Option<(String, u64)>,
    /// 节点吸收的辅码字母总数（击键图连续辅助码；其余路径恒 0）。
    pub aux: u8,
}

/// 单状态 DP 的状态：回溯靠 `prev_pos` + `prev_idx`，不携带前驱词串。
#[derive(Clone)]
struct DpEntry {
    log_prob: f64,
    prev_pos: usize,
    /// 前驱在 `dp[prev_pos]` 里的下标。K=1 时恒 0；多解时同一起点并存 K 条前驱，
    /// 光靠 `prev_pos` 定位不到是哪一条。
    prev_idx: usize,
    word: String,
    syl_mask: u64,
    /// 见 `WordNode::canon`（精确节点为 `None`，克隆不分配）。
    canon: Option<(String, u64)>,
    aux: u8,
    /// 起点到此处已拼出文本的哈希（与切分无关），K=1 时恒 0。
    text_key: u64,
}

/// 在 `prev` 之后接上 `word` 的文本哈希：逐字节 FNV-1a，故「西安|穿袜子」与「西安穿袜子」同值。
fn extend_text_key(prev: u64, word: &str) -> u64 {
    word.bytes()
        .fold(prev, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

const TEXT_KEY_SEED: u64 = 0xcbf2_9ce4_8422_2325;

/// 往降序的 top-K 列表里插入一条，超出 `k` 的丢弃。
///
/// 插入位置取「第一个严格小于它的位置」，即分数相等时保留先到的。K=1 时这与单路径 DP
/// 「严格大于才覆盖」等价，是 K=1 逐位不变的依据。
///
/// 同一位置已拼文本相同的两条只留分高者：往后怎么接都是同一句，留两条只会占掉名额
/// （学过的整句与它的拆分版会把备选挤掉）。
fn push_topk(list: &mut Vec<DpEntry>, entry: DpEntry, k: usize) {
    if k == 0 {
        return;
    }
    if let Some(i) = list.iter().position(|x| x.text_key == entry.text_key) {
        if list[i].log_prob >= entry.log_prob {
            return;
        }
        list.remove(i);
    }
    let pos = list
        .iter()
        .position(|x| x.log_prob < entry.log_prob)
        .unwrap_or(list.len());
    if pos >= k {
        return;
    }
    list.insert(pos, entry);
    list.truncate(k);
}

/// Viterbi 解码器
///
/// 节点权重（含单字惩罚/虚词加成/实体词加成）在 lattice 构建阶段由 `score_node`
/// 计算并写入 `WordNode.log_prob`，解码器只做最优路径 DP。
pub struct ViterbiDecoder;

impl Default for ViterbiDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl ViterbiDecoder {
    pub fn new() -> Self {
        Self
    }

    /// Viterbi 解码：找到最优词序列。`nodes[end]` = 所有在字节位置 `end` 结束的词，
    /// `input_len` 为输入字节长度。
    pub fn decode(&self, nodes: &[Vec<WordNode>], input_len: usize) -> ViterbiResult {
        if input_len == 0 {
            return ViterbiResult {
                words: Vec::new(),
                log_prob: 0.0,
                lexical_log_prob: 0.0,
                boundary: 0,
                pieces: None,
            };
        }
        Self::decode_dp(nodes, input_len)
    }

    /// 同 [`Self::decode`]，但返回至多 `k` 条解（按分数降序、文本互不相同，见 [`push_topk`]）。
    ///
    /// `k <= 1` 时与单路径 DP 逐位相同，默认配置走的就是这条（见 `k_of_one_matches_single_path_dp`）。
    ///
    pub fn decode_nbest(
        &self,
        nodes: &[Vec<WordNode>],
        input_len: usize,
        k: usize,
    ) -> Vec<ViterbiResult> {
        if input_len == 0 {
            return Vec::new();
        }
        if k <= 1 {
            let one = self.decode(nodes, input_len);
            return if one.words.is_empty() {
                Vec::new()
            } else {
                vec![one]
            };
        }
        Self::decode_dp_nbest(nodes, input_len, k)
    }

    /// 单状态 DP 的前 k 条（文本互不相同）。给「首选整句被屏蔽、要找替补」用。
    pub fn decode_nbest_lexical(
        &self,
        nodes: &[Vec<WordNode>],
        input_len: usize,
        k: usize,
    ) -> Vec<ViterbiResult> {
        if input_len == 0 {
            return Vec::new();
        }
        Self::decode_dp_nbest(nodes, input_len, k)
    }

    /// 单状态 DP：每个位置只保留一条最优路径。
    fn decode_dp(nodes: &[Vec<WordNode>], input_len: usize) -> ViterbiResult {
        Self::decode_dp_nbest(nodes, input_len, 1)
            .into_iter()
            .next()
            .unwrap_or(ViterbiResult {
                words: Vec::new(),
                log_prob: f64::NEG_INFINITY,
                lexical_log_prob: f64::NEG_INFINITY,
                boundary: 0,
                pieces: None,
            })
    }

    /// K-best DP：每个位置保留 top-K 条路径，回溯出至多 `k` 条整句解。
    ///
    /// `k == 1` 时与单路径 DP 逐位相同（tie-break 见 [`push_topk`]），默认
    /// `sentence_max_count = 1` 走的就是这条。
    ///
    /// 返回按分数降序、文本互不相同的至多 `k` 条：不同切分拼出同一串字时
    /// （`xi'an` 的 xi|an 与 xian、学过的整句与它的拆分）只留分高的那条，见 [`push_topk`]。
    fn decode_dp_nbest(nodes: &[Vec<WordNode>], input_len: usize, k: usize) -> Vec<ViterbiResult> {
        let k = k.max(1);
        // dp[i] = 到达位置 i 的 top-K 路径（降序）。空 = 该位置不可达。
        let mut dp: Vec<Vec<DpEntry>> = vec![Vec::new(); input_len + 1];
        dp[0].push(DpEntry {
            log_prob: 0.0,
            prev_pos: 0,
            prev_idx: 0,
            word: String::new(),
            syl_mask: 0,
            canon: None,
            aux: 0,
            text_key: if k > 1 { TEXT_KEY_SEED } else { 0 },
        });

        // nodes[end_pos] = 所有在字节位置 end_pos 结束的词（与 LatticeBuilder::build 的
        // 存储约定一致），不是 nodes[end_pos-1]。
        for end_pos in 1..=input_len {
            if end_pos >= nodes.len() {
                continue;
            }
            for node in &nodes[end_pos] {
                let start_pos = node.start;
                // 前驱的每一条都要试：次优整句往往正是「某一段换了个词」，
                // 只接前驱的最优线就退化回单路径了。
                for idx in 0..dp[start_pos].len() {
                    let prev = &dp[start_pos][idx];
                    if prev.log_prob == f64::NEG_INFINITY {
                        continue;
                    }
                    let entry = DpEntry {
                        log_prob: prev.log_prob + node.log_prob,
                        prev_pos: start_pos,
                        prev_idx: idx,
                        word: node.word.clone(),
                        syl_mask: node.syl_mask,
                        canon: node.canon.clone(),
                        aux: node.aux,
                        text_key: if k > 1 {
                            extend_text_key(prev.text_key, &node.word)
                        } else {
                            0
                        },
                    };
                    push_topk(&mut dp[end_pos], entry, k);
                }
            }
        }

        // 从最远可达位置回溯（整串走不通时退而求其次）。
        let mut end = input_len;
        while end > 0 && dp[end].is_empty() {
            end -= 1;
        }
        if end == 0 {
            return Vec::new();
        }

        let expressible = input_len <= 64;
        // 整串走不通时分数一律 NEG_INFINITY，哪怕 words 有内容：这是压制部分解的机制，
        // 放出真实分数会让没解释完整串的解与完整解竞争、抢走首选（见
        // `competing_cuts_coexist_and_are_ranked_by_frequency`）。改之前先想好谁接替这道压制。
        let full_reach = end == input_len;
        (0..dp[end].len())
            .map(|rank| {
                // 回溯第 rank 条：沿 (prev_pos, prev_idx) 往回走。
                let mut words = Vec::new();
                let mut boundary = 0u64;
                let mut has_canon = false;
                let (mut pos, mut idx) = (end, rank);
                while pos > 0 {
                    let entry = &dp[pos][idx];
                    if entry.word.is_empty() {
                        break;
                    }
                    words.push(entry.word.clone());
                    if expressible {
                        boundary |= entry.syl_mask << entry.prev_pos;
                    }
                    has_canon |= entry.canon.is_some();
                    (pos, idx) = (entry.prev_pos, entry.prev_idx);
                }
                words.reverse();
                // 只有路径上真有模糊节点才再走一遍收集片段：全精确时零分配。
                let pieces = has_canon.then(|| {
                    let mut out = Vec::with_capacity(words.len());
                    let (mut pos, mut idx) = (end, rank);
                    while pos > 0 {
                        let entry = &dp[pos][idx];
                        if entry.word.is_empty() {
                            break;
                        }
                        out.push(SentencePiece {
                            start: entry.prev_pos,
                            end: pos,
                            syl_mask: entry.syl_mask,
                            canon: entry.canon.clone(),
                            aux: entry.aux,
                        });
                        (pos, idx) = (entry.prev_pos, entry.prev_idx);
                    }
                    out.reverse();
                    out
                });
                let log_prob = if full_reach {
                    dp[end][rank].log_prob
                } else {
                    f64::NEG_INFINITY
                };
                ViterbiResult {
                    words,
                    log_prob,
                    lexical_log_prob: log_prob,
                    boundary: if expressible { boundary } else { 0 },
                    pieces,
                }
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "viterbi_tests.rs"]
mod tests;
