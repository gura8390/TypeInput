//! TypeInput 控制面板：常用设置 / 词库管理 / 关于。
//!
//! 独立按需进程，经本地命名管道 JSON-RPC 访问正在运行的输入法服务；自启动开关经
//! 本地 MCP 工具 `ime_set_autostart` 复用服务端逻辑（启动文件夹快捷方式，不写注册表）。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{self, Color32, CornerRadius, Frame, Margin, RichText, Shadow, Stroke};
use serde_json::{Value, json};
use std::io::{Read, Write};

const INK: Color32 = Color32::from_rgb(0x1a, 0x1a, 0x2e);
const PAPER: Color32 = Color32::from_rgb(0xf5, 0xf5, 0xf0);
const SURFACE: Color32 = Color32::WHITE;
const ACCENT: Color32 = Color32::from_rgb(0x0f, 0x34, 0x60);
const ACCENT_HOVER: Color32 = Color32::from_rgb(0x16, 0x21, 0x3e);
const ACCENT_LIGHT: Color32 = Color32::from_rgb(0xe9, 0x45, 0x60);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(0x2d, 0x2d, 0x2d);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(0x66, 0x66, 0x66);
const BORDER: Color32 = Color32::from_rgb(0xd0, 0xd0, 0xc8);
const HOVER: Color32 = Color32::from_rgb(0xea, 0xea, 0xe4);
const SUCCESS: Color32 = Color32::from_rgb(0x2d, 0x8f, 0x2d);
const ERROR: Color32 = Color32::from_rgb(0xd1, 0x34, 0x38);

static ICON_RGBA: &[u8] = include_bytes!("../assets/icon_64.rgba");
const AUTOSTART_LNK: &str = "TypeInput.lnk";
const LEGACY_AUTOSTART_LNK: &str = "清风输入法.lnk";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Settings,
    Dict,
    About,
}

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Tab::Settings => "常用设置",
            Tab::Dict => "词库管理",
            Tab::About => "关于",
        }
    }

    fn from_arg(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "dict" | "dictionary" => Tab::Dict,
            "about" | "version" => Tab::About,
            _ => Tab::Settings,
        }
    }
}

#[derive(Clone, Default)]
struct SystemInfo {
    version: String,
    build: String,
    variant: String,
    active_schema: String,
    data_dir: String,
}

#[derive(Clone, Default)]
struct DictOverview {
    user_words: u64,
    temp_words: u64,
    shadow_rules: u64,
}

#[derive(Clone, Default)]
struct SystemDictRow {
    id: String,
    label: String,
    enabled: bool,
    togglable: bool,
    count: u64,
    main: bool,
}

#[derive(Clone, Default)]
struct WordRow {
    code: String,
    text: String,
    weight: i64,
    selected: bool,
}

struct PanelApp {
    tab: Tab,
    service_ok: bool,
    connect_error: String,
    info: SystemInfo,
    schemas: Vec<(String, String)>,
    schemas_loaded: bool,
    settings_loaded: bool,
    per_page: i64,
    font_size: f64,
    comment_enabled: bool,
    status_enabled: bool,
    autostart: bool,
    dict_loaded: bool,
    dict_overview: DictOverview,
    sys_dicts: Vec<SystemDictRow>,
    user_words: Vec<WordRow>,
    dict_total: usize,
    dict_query: String,
    confirm_clear: bool,
    message: Option<(String, bool)>,
}

impl PanelApp {
    fn new(cc: &eframe::CreationContext<'_>, tab: Tab) -> Self {
        setup_fonts(&cc.egui_ctx);
        apply_magazine_theme(&cc.egui_ctx);
        let mut app = Self {
            tab,
            service_ok: false,
            connect_error: String::new(),
            info: SystemInfo::default(),
            schemas: Vec::new(),
            schemas_loaded: false,
            settings_loaded: false,
            per_page: 7,
            font_size: 0.0,
            comment_enabled: true,
            status_enabled: true,
            autostart: autostart_enabled(),
            dict_loaded: false,
            dict_overview: DictOverview::default(),
            sys_dicts: Vec::new(),
            user_words: Vec::new(),
            dict_total: 0,
            dict_query: String::new(),
            confirm_clear: false,
            message: None,
        };
        app.refresh_all();
        app
    }

    fn set_msg(&mut self, text: impl Into<String>, error: bool) {
        self.message = Some((text.into(), error));
    }

    fn refresh_all(&mut self) {
        match load_info() {
            Ok(info) => {
                self.service_ok = true;
                self.connect_error.clear();
                self.info = info;
                self.refresh_schemas();
                self.load_settings();
                self.autostart = autostart_enabled();
                self.load_dict();
            }
            Err(e) => {
                self.service_ok = false;
                self.connect_error = e;
            }
        }
    }

    fn refresh_schemas(&mut self) {
        if let Ok(items) = rpc("schema.list", json!({}))
            && let Some(arr) = items.as_array()
        {
            self.schemas = arr
                .iter()
                .filter_map(|it| {
                    Some((
                        it.get("id")?.as_str()?.to_string(),
                        it.get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    ))
                })
                .collect();
            self.schemas_loaded = true;
        }
    }

    fn schema_name(&self, id: &str) -> String {
        self.schemas
            .iter()
            .find(|(sid, _)| sid == id)
            .map(|(_, name)| {
                if name.is_empty() {
                    id.to_string()
                } else {
                    name.clone()
                }
            })
            .unwrap_or_else(|| id.to_string())
    }

    fn load_settings(&mut self) {
        let per_page = get_config("ui.candidate.per_page")
            .ok()
            .and_then(|v| v.as_i64())
            .unwrap_or(7);
        let font_size = get_config("ui.candidate.font_size")
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let comment_enabled = get_config("ui.comment.enabled")
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let status_enabled = get_config("ui.status.enabled")
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        self.per_page = per_page.clamp(1, 9);
        self.font_size = font_size.clamp(0.0, 32.0);
        self.comment_enabled = comment_enabled;
        self.status_enabled = status_enabled;
        self.settings_loaded = true;
    }

    fn load_dict(&mut self) {
        let schema = self.info.active_schema.clone();
        if schema.is_empty() {
            return;
        }
        if let Ok(v) = rpc("dict.stats", json!({}))
            && let Some(arr) = v.as_array()
            && let Some(row) = arr
                .iter()
                .find(|r| r.get("schemaId").and_then(Value::as_str) == Some(schema.as_str()))
        {
            self.dict_overview = DictOverview {
                user_words: row.get("userWords").and_then(Value::as_u64).unwrap_or(0),
                temp_words: row.get("tempWords").and_then(Value::as_u64).unwrap_or(0),
                shadow_rules: row.get("shadowRules").and_then(Value::as_u64).unwrap_or(0),
            };
        }
        self.load_sys_dicts(&schema);
        self.load_user_words();
        self.dict_loaded = true;
    }

    fn load_sys_dicts(&mut self, schema: &str) {
        if let Ok(v) = rpc("sysDict.categories", json!({ "schema": schema }))
            && let Some(arr) = v.as_array()
        {
            self.sys_dicts = arr
                .iter()
                .map(|r| SystemDictRow {
                    id: r
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    label: r
                        .get("label")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    enabled: r.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                    togglable: r.get("togglable").and_then(Value::as_bool).unwrap_or(false),
                    count: r.get("count").and_then(Value::as_u64).unwrap_or(0),
                    main: r.get("source").and_then(Value::as_str) == Some("main"),
                })
                .collect();
        }
    }

    fn load_user_words(&mut self) {
        let schema = self.info.active_schema.clone();
        if schema.is_empty() {
            return;
        }
        if let Ok(v) = rpc(
            "dict.listPaged",
            json!({
                "schemaId": schema,
                "query": self.dict_query.trim(),
                "limit": 100,
                "offset": 0,
            }),
        ) {
            self.user_words = v
                .get("items")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|r| WordRow {
                            code: r
                                .get("code")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            text: r
                                .get("text")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            weight: r.get("weight").and_then(Value::as_i64).unwrap_or(0),
                            selected: false,
                        })
                        .collect()
                })
                .unwrap_or_default();
            self.dict_total = v.get("total").and_then(Value::as_u64).unwrap_or(0) as usize;
        }
    }

    fn reload_after_dict_change(&mut self) {
        let schema = self.info.active_schema.clone();
        if schema.is_empty() {
            return;
        }
        if let Ok(v) = rpc("dict.stats", json!({}))
            && let Some(arr) = v.as_array()
            && let Some(row) = arr
                .iter()
                .find(|r| r.get("schemaId").and_then(Value::as_str) == Some(schema.as_str()))
        {
            self.dict_overview = DictOverview {
                user_words: row.get("userWords").and_then(Value::as_u64).unwrap_or(0),
                temp_words: row.get("tempWords").and_then(Value::as_u64).unwrap_or(0),
                shadow_rules: row.get("shadowRules").and_then(Value::as_u64).unwrap_or(0),
            };
        }
        self.load_user_words();
    }

    fn apply_setting(&mut self, key: &str, value: Value) -> bool {
        match set_config_item(key, value) {
            Ok(needs_restart) => {
                if needs_restart {
                    self.set_msg("已保存，重启输入法服务后生效", false);
                } else {
                    self.set_msg("已保存并立即生效", false);
                }
                true
            }
            Err(e) => {
                self.set_msg(format!("保存失败：{e}"), true);
                false
            }
        }
    }

    fn retry_connect(&mut self) {
        self.refresh_all();
    }

    fn start_service(&mut self) {
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("wind_input.exe")));
        let Some(exe) = exe else {
            self.set_msg("未找到同目录下的 wind_input.exe", true);
            return;
        };
        if !exe.exists() {
            self.set_msg(format!("未找到 {}", exe.display()), true);
            return;
        }
        let spawned = std::process::Command::new(&exe)
            .current_dir(exe.parent().unwrap_or(std::path::Path::new(".")))
            .spawn();
        match spawned {
            Ok(_) => self.set_msg("已启动 TypeInput 服务，请稍候…", false),
            Err(e) => self.set_msg(format!("启动服务失败：{e}"), true),
        }
    }

    fn open_dir(path: Option<PathBuf>) {
        let Some(dir) = path else { return };
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
    }

    fn render_offline(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(70.0);
            ui.label(
                RichText::new("TypeInput 后台服务未运行")
                    .size(24.0)
                    .color(INK),
            );
            ui.add_space(10.0);
            ui.label(
                RichText::new("控制面板需要连接本机输入法服务后才能读取和修改设置。")
                    .size(14.0)
                    .color(TEXT_SECONDARY),
            );
            if !self.connect_error.is_empty() {
                ui.add_space(12.0);
                ui.label(RichText::new(&self.connect_error).size(12.0).color(ERROR));
            }
            ui.add_space(20.0);
            ui.horizontal(|ui| {
                if primary_button(ui, "重试连接").clicked() {
                    self.retry_connect();
                }
                ui.add_space(8.0);
                if secondary_button(ui, "启动服务").clicked() {
                    self.start_service();
                }
            });
        });
    }

    fn render_settings(&mut self, ui: &mut egui::Ui) {
        section_title(ui, "常用设置");
        caption(ui, "设置写入用户配置并立即热生效；需要重启的项会明确提示。");
        ui.add_space(6.0);

        card(ui, |ui| {
            ui.label(RichText::new("候选与显示").size(16.0).color(INK));
            ui.add_space(4.0);

            let mut per_page = self.per_page;
            let resp = ui.add(
                egui::Slider::new(&mut per_page, 3..=9)
                    .text("每页候选数")
                    .integer(),
            );
            if resp.changed() {
                self.per_page = per_page;
                if self.apply_setting("ui.candidate.per_page", json!(per_page)) {
                    // persisted
                }
            }

            ui.add_space(4.0);
            let mut font_size = self.font_size;
            let resp = ui.add(
                egui::Slider::new(&mut font_size, 0.0..=32.0)
                    .text("候选字号（0 为自动）")
                    .step_by(1.0),
            );
            if resp.changed() {
                self.font_size = font_size;
                self.apply_setting("ui.candidate.font_size", json!(font_size));
            }

            ui.add_space(4.0);
            let mut comment = self.comment_enabled;
            if ui.checkbox(&mut comment, "显示候选注释").changed() {
                self.comment_enabled = comment;
                self.apply_setting("ui.comment.enabled", json!(comment));
            }
            let mut status = self.status_enabled;
            if ui.checkbox(&mut status, "显示状态提示气泡").changed() {
                self.status_enabled = status;
                self.apply_setting("ui.status.enabled", json!(status));
            }
        });

        ui.add_space(14.0);
        card(ui, |ui| {
            ui.label(RichText::new("系统").size(16.0).color(INK));
            ui.add_space(4.0);
            let mut autostart = self.autostart;
            if ui.checkbox(&mut autostart, "登录时自动启动").changed() {
                match set_autostart_via_mcp(autostart) {
                    Ok(()) => {
                        self.autostart = autostart;
                        self.set_msg(
                            if autostart {
                                "已开启登录自启动"
                            } else {
                                "已关闭登录自启动"
                            },
                            false,
                        );
                    }
                    Err(e) => {
                        self.set_msg(format!("设置登录自启动失败：{e}"), true);
                    }
                }
            }
            caption(ui, "通过 Windows 启动文件夹快捷方式实现，不写入注册表。");
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if secondary_button(ui, "打开配置目录").clicked() {
                    Self::open_dir(wind_config::Config::user_config_dir());
                }
                if secondary_button(ui, "打开用户数据目录").clicked() {
                    Self::open_dir(Some(PathBuf::from(&self.info.data_dir)));
                }
                if secondary_button(ui, "重新加载配置").clicked() {
                    match rpc("config.reload", json!({})) {
                        Ok(v) => {
                            self.load_settings();
                            let needs = v
                                .get("needsRestart")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            self.set_msg(
                                if needs {
                                    "配置已重新加载；部分设置需要重启服务后生效"
                                } else {
                                    "配置已重新加载并生效"
                                },
                                false,
                            );
                        }
                        Err(e) => self.set_msg(format!("重新加载配置失败：{e}"), true),
                    }
                }
                if secondary_button(ui, "重启服务").clicked() {
                    match rpc("system.restart", json!({})) {
                        Ok(_) => self.set_msg("已发送重启请求，请稍候点击“重试连接”", false),
                        Err(e) => self.set_msg(format!("重启服务失败：{e}"), true),
                    }
                }
            });
        });
    }

    fn render_dict(&mut self, ui: &mut egui::Ui) {
        section_title(ui, "词库管理");
        let schema = self.info.active_schema.clone();
        ui.horizontal(|ui| {
            ui.label(RichText::new("当前方案：").size(14.0).color(TEXT_PRIMARY));
            let label = self.schema_name(&schema);
            ui.label(RichText::new(label).size(14.0).color(ACCENT));
            ui.add_space(12.0);
            ui.label(
                RichText::new(format!(
                    "用户词 {}  ·  临时词 {}  ·  隐藏规则 {}",
                    self.dict_overview.user_words,
                    self.dict_overview.temp_words,
                    self.dict_overview.shadow_rules
                ))
                .size(13.0)
                .color(TEXT_SECONDARY),
            );
        });
        ui.add_space(6.0);

        ui.label(RichText::new("系统词库").size(16.0).color(INK));
        ui.add_space(4.0);
        let mut toggled: Option<(String, bool)> = None;
        egui::ScrollArea::vertical()
            .id_salt("sys_dicts_scroll")
            .max_height(150.0)
            .show(ui, |ui| {
                if self.sys_dicts.is_empty() {
                    ui.label(
                        RichText::new("暂无可显示的系统词库")
                            .size(13.0)
                            .color(TEXT_SECONDARY),
                    );
                }
                for row in &mut self.sys_dicts {
                    ui.horizontal(|ui| {
                        let mut enabled = row.enabled;
                        let resp =
                            ui.add_enabled(row.togglable, egui::Checkbox::new(&mut enabled, ""));
                        if resp.changed() {
                            toggled = Some((row.id.clone(), enabled));
                        }
                        let name = if row.label.is_empty() {
                            row.id.as_str()
                        } else {
                            row.label.as_str()
                        };
                        let suffix = if row.main { "（主库）" } else { "" };
                        ui.label(
                            RichText::new(format!("{name}{suffix}"))
                                .size(13.0)
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new(format!("{} 条", row.count))
                                .size(12.0)
                                .color(TEXT_SECONDARY),
                        );
                        if !row.togglable && !row.main {
                            ui.label(RichText::new("不可切换").size(12.0).color(TEXT_SECONDARY));
                        }
                    });
                }
            });
        if let Some((dict_id, enabled)) = toggled {
            match rpc(
                "schema.setDictEnabled",
                json!({ "id": schema, "dictId": dict_id, "enabled": enabled }),
            ) {
                Ok(_) => {
                    self.set_msg(
                        if enabled {
                            "词库已启用"
                        } else {
                            "词库已停用"
                        },
                        false,
                    );
                    self.load_sys_dicts(&schema);
                }
                Err(e) => self.set_msg(format!("切换词库失败：{e}"), true),
            }
        }

        ui.add_space(12.0);
        ui.label(RichText::new("用户词库").size(16.0).color(INK));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.dict_query)
                    .hint_text("搜索编码或词语")
                    .desired_width(220.0),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.load_user_words();
            }
            if secondary_button(ui, "搜索").clicked() {
                self.load_user_words();
            }
            if secondary_button(ui, "刷新").clicked() {
                self.load_dict();
                self.set_msg("词库数据已刷新", false);
            }
            ui.label(
                RichText::new(format!("共 {} 条用户词", self.dict_total))
                    .size(12.0)
                    .color(TEXT_SECONDARY),
            );
        });
        ui.add_space(6.0);

        let rows_h = (ui.available_height() - 54.0).max(120.0);
        egui::ScrollArea::vertical()
            .id_salt("user_words_scroll")
            .max_height(rows_h)
            .show(ui, |ui| {
                egui::Grid::new("user_words_grid")
                    .num_columns(4)
                    .striped(true)
                    .spacing([16.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("选").size(12.0).color(TEXT_SECONDARY));
                        ui.label(RichText::new("编码").size(12.0).color(TEXT_SECONDARY));
                        ui.label(RichText::new("词语").size(12.0).color(TEXT_SECONDARY));
                        ui.label(RichText::new("权重").size(12.0).color(TEXT_SECONDARY));
                        ui.end_row();
                        if self.user_words.is_empty() {
                            ui.label("");
                            ui.label(RichText::new("暂无用户词").size(13.0).color(TEXT_SECONDARY));
                            ui.label("");
                            ui.label("");
                            ui.end_row();
                        }
                        for row in &mut self.user_words {
                            ui.checkbox(&mut row.selected, "");
                            ui.label(RichText::new(&row.code).size(13.0).color(ACCENT));
                            ui.label(RichText::new(&row.text).size(13.0).color(TEXT_PRIMARY));
                            ui.label(
                                RichText::new(row.weight.to_string())
                                    .size(13.0)
                                    .color(TEXT_SECONDARY),
                            );
                            ui.end_row();
                        }
                    });
            });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let selected: Vec<(String, String)> = self
                .user_words
                .iter()
                .filter(|w| w.selected)
                .map(|w| (w.code.clone(), w.text.clone()))
                .collect();
            let del = ui.add_enabled(!selected.is_empty(), egui::Button::new("删除所选"));
            if del.clicked() {
                let mut ok = 0usize;
                let mut first_err: Option<String> = None;
                for (code, text) in &selected {
                    match rpc(
                        "dict.remove",
                        json!({ "schemaId": schema, "code": code, "text": text }),
                    ) {
                        Ok(_) => ok += 1,
                        Err(e) => {
                            if first_err.is_none() {
                                first_err = Some(e);
                            }
                        }
                    }
                }
                if let Some(e) = first_err {
                    self.set_msg(format!("删除用户词失败：{e}"), true);
                } else {
                    self.reload_after_dict_change();
                    self.set_msg(format!("已删除 {ok} 条用户词"), false);
                }
            }
            let clear_btn = ui.add_enabled(
                self.dict_overview.user_words > 0,
                egui::Button::new("清空用户词…"),
            );
            if clear_btn.clicked() {
                self.confirm_clear = true;
            }
        });
    }

    fn render_about(&mut self, ui: &mut egui::Ui) {
        section_title(ui, "关于");
        ui.add_space(8.0);
        ui.label(RichText::new("TypeInput").size(28.0).color(INK));
        ui.label(
            RichText::new("极简、低内存 Windows 双拼输入法")
                .size(14.0)
                .color(TEXT_SECONDARY),
        );
        ui.add_space(14.0);
        card(ui, |ui| {
            grid_row(ui, "版本", &self.info.version);
            grid_row(
                ui,
                "构建",
                if self.info.build.is_empty() {
                    "—"
                } else {
                    self.info.build.as_str()
                },
            );
            grid_row(
                ui,
                "运行形态",
                if self.info.variant.is_empty() {
                    "标准安装"
                } else {
                    self.info.variant.as_str()
                },
            );
            grid_row(ui, "当前方案", &self.schema_name(&self.info.active_schema));
            let variant = if wind_config::variant::is_portable() {
                "便携模式"
            } else {
                "标准安装"
            };
            grid_row(ui, "数据模式", variant);
        });
        ui.add_space(12.0);
        card(ui, |ui| {
            ui.label(RichText::new("开源与致谢").size(16.0).color(INK));
            ui.add_space(4.0);
            body(
                ui,
                "本项目基于开源项目 清风输入法（huanfeng/WindInput，GPL-3.0）裁剪与改造。",
            );
            body(
                ui,
                "本项目是清风输入法（WindInput）的非官方分支，与原项目及其作者无关。",
            );
            body(
                ui,
                "词库：白霜拼音（rime-frost）。整句重排：Qwen2.5 / llama.cpp（纯 CPU）。",
            );
            body(
                ui,
                "感谢上游作者及社区在 TSF 输入法外壳与 Rust 拼音引擎方面的工作。",
            );
        });
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            if secondary_button(ui, "打开应用目录").clicked() {
                Self::open_dir(
                    std::env::current_exe()
                        .ok()
                        .and_then(|p| p.parent().map(PathBuf::from)),
                );
            }
            if secondary_button(ui, "打开日志目录").clicked() {
                Self::open_dir(wind_config::Config::log_dir());
            }
            if secondary_button(ui, "打开数据目录").clicked() {
                Self::open_dir(Some(PathBuf::from(&self.info.data_dir)));
            }
        });
    }

    fn render_confirm_clear(&mut self, ctx: &egui::Context) {
        if !self.confirm_clear {
            return;
        }
        let mut open = true;
        let mut do_clear = false;
        let mut do_cancel = false;
        egui::Window::new("清空用户词")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                body(ui, "确定要清空当前方案下的全部用户词吗？此操作不可撤销。");
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, "确认清空").clicked() {
                        do_clear = true;
                    }
                    if secondary_button(ui, "取消").clicked() {
                        do_cancel = true;
                    }
                });
            });
        if do_clear {
            let schema = self.info.active_schema.clone();
            match rpc("dict.clear", json!({ "schemaId": schema })) {
                Ok(n) => {
                    self.set_msg(
                        format!("已清空用户词（{} 条）", n.as_u64().unwrap_or(0)),
                        false,
                    );
                    self.reload_after_dict_change();
                }
                Err(e) => self.set_msg(format!("清空用户词失败：{e}"), true),
            }
            self.confirm_clear = false;
        } else if do_cancel || !open {
            self.confirm_clear = false;
        }
    }
}

impl eframe::App for PanelApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 全局快捷键：Ctrl+1/2/3 切页签；Esc 关闭（确认框展示时 Esc 仅取消确认框）。
        let (ctrl_digit, esc) = ctx.input(|i| {
            (
                [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3]
                    .iter()
                    .position(|k| i.modifiers.ctrl && i.key_pressed(*k)),
                i.key_pressed(egui::Key::Escape),
            )
        });
        if let Some(idx) = ctrl_digit {
            self.tab = [Tab::Settings, Tab::Dict, Tab::About][idx];
        }
        if esc && !self.confirm_clear {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        if !self.service_ok {
            egui::CentralPanel::default()
                .frame(Frame::new().fill(PAPER).inner_margin(Margin::same(20)))
                .show(ctx, |ui| self.render_offline(ui));
            ctx.request_repaint_after(Duration::from_secs(2));
            return;
        }

        egui::TopBottomPanel::top("header")
            .frame(
                Frame::new()
                    .fill(PAPER)
                    .inner_margin(Margin::symmetric(20, 12)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("TypeInput").size(20.0).color(INK));
                    ui.label(RichText::new("· 控制面板").size(14.0).color(TEXT_SECONDARY));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("v{}", self.info.version))
                                .size(12.0)
                                .color(TEXT_SECONDARY),
                        );
                    });
                });
            });

        egui::TopBottomPanel::bottom("status")
            .frame(
                Frame::new()
                    .fill(SURFACE)
                    .inner_margin(Margin::symmetric(20, 8)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let dot_color = if self.service_ok { SUCCESS } else { ERROR };
                    ui.label(RichText::new("●").size(12.0).color(dot_color));
                    let schema = if self.info.active_schema.is_empty() {
                        "—".to_string()
                    } else {
                        self.schema_name(&self.info.active_schema)
                    };
                    ui.label(
                        RichText::new(format!("状态：已连接 · 当前方案：{schema}"))
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                    );
                    if let Some((msg, is_err)) = &self.message {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(msg).size(12.0).color(if *is_err {
                                ERROR
                            } else {
                                SUCCESS
                            }));
                        });
                    }
                });
            });

        egui::SidePanel::left("nav")
            .exact_width(172.0)
            .resizable(false)
            .frame(Frame::new().fill(PAPER).inner_margin(Margin::same(16)))
            .show(ctx, |ui| {
                ui.add_space(4.0);
                for tab in [Tab::Settings, Tab::Dict, Tab::About] {
                    let selected = self.tab == tab;
                    let text = RichText::new(tab.label()).size(15.0).color(if selected {
                        Color32::WHITE
                    } else {
                        TEXT_PRIMARY
                    });
                    let btn = egui::Button::new(text)
                        .min_size(egui::vec2(140.0, 36.0))
                        .fill(if selected {
                            ACCENT
                        } else {
                            Color32::TRANSPARENT
                        })
                        .stroke(Stroke::new(1.0, if selected { ACCENT } else { BORDER }))
                        .corner_radius(CornerRadius::same(2));
                    if ui.add(btn).clicked() {
                        self.tab = tab;
                    }
                    ui.add_space(6.0);
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.label(
                        RichText::new("Ctrl+1/2/3 切换页签")
                            .size(11.0)
                            .color(TEXT_SECONDARY),
                    );
                });
            });

        egui::CentralPanel::default()
            .frame(Frame::new().fill(PAPER).inner_margin(Margin::same(20)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("main_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.tab {
                        Tab::Settings => self.render_settings(ui),
                        Tab::Dict => self.render_dict(ui),
                        Tab::About => self.render_about(ui),
                    });
            });

        self.render_confirm_clear(ctx);
    }
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // 使用 Windows 自带中文字体，不再把第三方商业字体打进仓库/安装包。
    // 优先 Microsoft YaHei UI（msyh.ttc 的 face 1），依次回退到微软雅黑、宋体、黑体。
    let candidates: [(&str, u32); 4] = [
        (r"C:\Windows\Fonts\msyh.ttc", 1),
        (r"C:\Windows\Fonts\msyh.ttc", 0),
        (r"C:\Windows\Fonts\simsun.ttc", 0),
        (r"C:\Windows\Fonts\simhei.ttf", 0),
    ];
    if let Some((bytes, index)) = candidates
        .iter()
        .find_map(|(path, index)| std::fs::read(path).ok().map(|bytes| (bytes, *index)))
    {
        let mut data = egui::FontData::from_owned(bytes);
        data.index = index;
        fonts
            .font_data
            .insert("typeinput_system_cjk".to_owned(), Arc::new(data));
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "typeinput_system_cjk".to_owned());
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .push("typeinput_system_cjk".to_owned());
    }
    ctx.set_fonts(fonts);
}

fn apply_magazine_theme(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(12.0, 10.0);
    style.spacing.button_padding = egui::vec2(14.0, 7.0);
    style.spacing.window_margin = egui::Margin::same(20);

    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = PAPER;
    visuals.window_fill = PAPER;
    visuals.extreme_bg_color = SURFACE;
    visuals.window_stroke = Stroke::new(1.0, BORDER);
    visuals.window_corner_radius = CornerRadius::same(2);
    visuals.window_shadow = Shadow::NONE;
    visuals.popup_shadow = Shadow::NONE;

    visuals.widgets.noninteractive.bg_fill = PAPER;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(2);

    visuals.widgets.inactive.bg_fill = Color32::TRANSPARENT;
    visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(2);

    visuals.widgets.hovered.bg_fill = HOVER;
    visuals.widgets.hovered.weak_bg_fill = HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, INK);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(2);

    visuals.widgets.active.bg_fill = HOVER;
    visuals.widgets.active.weak_bg_fill = HOVER;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, INK);
    visuals.widgets.active.corner_radius = CornerRadius::same(2);

    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);

    style.visuals = visuals;
    ctx.set_style(style);
}

fn section_title(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(22.0).color(INK));
    ui.add_space(2.0);
}

fn caption(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(TEXT_SECONDARY));
}

fn body(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(14.0).color(TEXT_PRIMARY));
}

fn grid_row(ui: &mut egui::Ui, key: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [84.0, 20.0],
            egui::Label::new(RichText::new(key).size(13.0).color(TEXT_SECONDARY)),
        );
        ui.label(RichText::new(value).size(14.0).color(TEXT_PRIMARY));
    });
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn primary_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.scope(|ui| {
        let v = ui.visuals_mut();
        v.widgets.inactive.weak_bg_fill = ACCENT;
        v.widgets.inactive.bg_fill = ACCENT;
        v.widgets.inactive.bg_stroke = Stroke::NONE;
        v.widgets.hovered.weak_bg_fill = ACCENT_HOVER;
        v.widgets.hovered.bg_fill = ACCENT_HOVER;
        v.widgets.hovered.bg_stroke = Stroke::NONE;
        v.widgets.active.weak_bg_fill = ACCENT_LIGHT;
        v.widgets.active.bg_fill = ACCENT_LIGHT;
        v.widgets.active.bg_stroke = Stroke::NONE;

        let btn = egui::Button::new(RichText::new(text).size(14.0).color(Color32::WHITE))
            .min_size(egui::vec2(0.0, 36.0))
            .corner_radius(CornerRadius::same(2));
        ui.add(btn)
    })
    .inner
}

fn secondary_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let btn = egui::Button::new(RichText::new(text).size(13.0).color(TEXT_PRIMARY))
        .min_size(egui::vec2(0.0, 32.0))
        .corner_radius(CornerRadius::same(2));
    ui.add(btn)
}

fn rpc(method: &str, params: Value) -> Result<Value, String> {
    let suffix = wind_config::variant::pipe_suffix();
    wind_rpc::client::call(suffix, method, params).map_err(|e| format!("{e:#}"))
}

fn get_config(key: &str) -> Result<Value, String> {
    let r = rpc("config.getItem", json!({ "key": key }))?;
    r.get("value")
        .cloned()
        .ok_or_else(|| format!("读取配置 {key} 失败：回包缺少 value"))
}

fn set_config_item(key: &str, value: Value) -> Result<bool, String> {
    let r = rpc(
        "config.setItems",
        json!({ "items": [{ "key": key, "value": value }] }),
    )?;
    let applied = r.get("applied").and_then(Value::as_u64).unwrap_or(0);
    if applied == 0 {
        let reason = r
            .get("skipped")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|it| it.get("reason"))
            .and_then(Value::as_str)
            .unwrap_or("参数校验未通过");
        return Err(reason.to_string());
    }
    Ok(r.get("needsRestart")
        .and_then(Value::as_bool)
        .unwrap_or(false))
}

fn load_info() -> Result<SystemInfo, String> {
    let info = rpc("system.info", json!({}))?;
    let active = info
        .get("activeSchema")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let active = if active.is_empty() {
        rpc("schema.active", json!({}))
            .ok()
            .and_then(|v| v.get("id").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default()
    } else {
        active
    };
    Ok(SystemInfo {
        version: info
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("未知")
            .to_string(),
        build: info
            .get("build")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        variant: info
            .get("variant")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        active_schema: active,
        data_dir: info
            .get("dataDir")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}

fn autostart_path() -> Option<PathBuf> {
    autostart_path_named(AUTOSTART_LNK)
}

fn legacy_autostart_path() -> Option<PathBuf> {
    autostart_path_named(LEGACY_AUTOSTART_LNK)
}

fn autostart_path_named(name: &str) -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| {
        PathBuf::from(a)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup")
            .join(name)
    })
}

fn autostart_enabled() -> bool {
    autostart_path().is_some_and(|p| p.is_file())
        || legacy_autostart_path().is_some_and(|p| p.is_file())
}

fn set_autostart_via_mcp(enabled: bool) -> Result<(), String> {
    mcp_call("ime_set_autostart", &json!({ "enabled": enabled })).map(|_| ())
}

fn mcp_call(tool: &str, args: &Value) -> Result<Value, String> {
    let port = std::env::var("WIND_MCP_PORT")
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .unwrap_or(17325);
    if port == 0 {
        return Err("本地 MCP 服务已禁用，无法修改登录自启动".to_string());
    }
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": tool, "arguments": args }
    })
    .to_string();
    let mut stream = TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(1000),
    )
    .map_err(|e| format!("连接本地 MCP 服务失败：{e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(3000)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(3000)));
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("发送 MCP 请求失败：{e}"))?;
    let mut buf = Vec::new();
    stream
        .read_to_end(&mut buf)
        .map_err(|e| format!("读取 MCP 响应失败：{e}"))?;
    let text = String::from_utf8_lossy(&buf);
    let (_, payload) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| "MCP 响应格式异常".to_string())?;
    let v: Value = serde_json::from_str(payload).map_err(|e| format!("解析 MCP 响应失败：{e}"))?;
    if let Some(err) = v.get("error") {
        return Err(err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("MCP 调用失败")
            .to_string());
    }
    let result = v
        .get("result")
        .ok_or_else(|| "MCP 响应缺少 result".to_string())?;
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        let msg = result
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .unwrap_or("MCP 工具返回错误");
        return Err(msg.to_string());
    }
    Ok(result
        .get("structuredContent")
        .cloned()
        .unwrap_or(Value::Null))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut tab = Tab::Settings;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--tab" => {
                if let Some(v) = args.get(i + 1) {
                    tab = Tab::from_arg(v);
                    i += 1;
                }
            }
            s if s.starts_with("--tab=") => {
                tab = Tab::from_arg(&s["--tab=".len()..]);
            }
            _ => {}
        }
        i += 1;
    }

    let viewport = egui::ViewportBuilder::default()
        .with_title("TypeInput · 控制面板")
        .with_inner_size([800.0, 600.0])
        .with_min_inner_size([660.0, 500.0])
        .with_icon(Arc::new(egui::IconData {
            rgba: ICON_RGBA.to_vec(),
            width: 64,
            height: 64,
        }));
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let _ = eframe::run_native(
        "TypeInput · 控制面板",
        options,
        Box::new(move |cc| Ok(Box::new(PanelApp::new(cc, tab)))),
    );
}
