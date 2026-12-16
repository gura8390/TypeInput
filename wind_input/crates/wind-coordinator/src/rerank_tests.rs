use super::*;

/// 失焦/切输入法等路径调用的 clear_context 必须立即清空前文与时间戳。
#[test]
fn clear_context_empties_left_context_immediately() {
    let svc = RerankService::new();
    svc.note_committed_text("你好");
    assert_eq!(svc.status().left_context, "你好");
    svc.clear_context();
    assert_eq!(svc.status().left_context, "");
}

/// 超过 10 秒无新上屏时，状态查询本身也要反映前文已过期（不等下一次提交）。
#[test]
fn status_clears_expired_left_context() {
    let svc = RerankService::new();
    svc.note_committed_text("今天天气真好");
    {
        let mut s = svc.shared.lock().unwrap_or_else(|e| e.into_inner());
        s.last_commit_at = Some(Instant::now() - Duration::from_secs(CONTEXT_EXPIRE_SECS + 1));
    }
    let st = svc.status();
    assert_eq!(st.left_context, "");
    let s = svc.shared.lock().unwrap_or_else(|e| e.into_inner());
    assert!(s.last_commit_at.is_none());
}
