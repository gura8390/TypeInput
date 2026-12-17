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

/// `warmup_syllables = 0` 表示关闭预热；关闭重排或模型已加载时也不触发。
#[test]
fn warmup_threshold_and_disable_switch() {
    assert!(!should_warmup(true, 0, 99, false, true));
    assert!(should_warmup(true, 4, 4, false, true));
    assert!(!should_warmup(true, 4, 3, false, true));
    assert!(!should_warmup(false, 4, 4, false, true));
    assert!(!should_warmup(true, 4, 4, true, true));
    assert!(!should_warmup(true, 4, 4, false, false));
}

/// 内存压力下立即提前卸载；电池供电下闲置 30 秒提前卸载；外接电源且内存正常时不提前卸载。
#[test]
fn early_unload_reason_on_memory_pressure_and_battery_idle() {
    assert_eq!(
        early_unload_reason(false, EARLY_UNLOAD_MEMORY_LOAD, Duration::ZERO),
        Some("系统内存占用较高")
    );
    assert_eq!(
        early_unload_reason(true, 0, Duration::from_secs(BATTERY_IDLE_UNLOAD_SECS)),
        Some("电池供电且 worker 已闲置")
    );
    assert_eq!(
        early_unload_reason(true, 0, Duration::from_secs(BATTERY_IDLE_UNLOAD_SECS - 1)),
        None
    );
    assert_eq!(
        early_unload_reason(false, 0, Duration::from_secs(3600)),
        None
    );
}
