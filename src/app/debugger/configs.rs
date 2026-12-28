//! Launch configurations: Debug: Add Configuration's form, writing the draft to
//! `.croft/launch.json`, and Debug: Select and Start Debugging's picker.

use super::*;

impl App {
    /// 用户尚未显式选择调试目标时，默认选中本工作区 `.croft/launch.json`
    /// 里的第一个可见配置（Croft 原生配置），让 Run and Debug 的主按钮和 F5
    /// 直接指向它（例如 N20 工作区直接显示 `Debug N20 Cortex-M3`）。
    /// `.vscode/launch.json` 里的 VS Code 配置不自动选中，避免默认落到
    /// Croft 不支持的类型上；显式切回 active file 后不再自动选回。
    pub(in crate::app) fn ensure_default_debug_config(&mut self) {
        if self.debug_target_explicit
            || self.selected_debug_config.is_some()
            || self.selected_debug_compound.is_some()
        {
            return;
        }
        let root = self.active_workspace_root();
        if let Some(cfg) = crate::dap::configs::discover_configs(&root)
            .into_iter()
            .find(|c| c.source == ".croft/launch.json" && !c.hidden())
        {
            self.selected_debug_config = Some(cfg.name);
            self.selected_debug_compound = None;
        }
    }

    /// 可见的配置/compound 行（与配置选择器同过滤、同排序）。
    /// 返回 `(ListRow, 名称)`：选择器与 Run and Debug 空状态内嵌列表共用
    /// id/label，名称用于高亮当前选中的目标。
    pub(in crate::app) fn visible_debug_config_rows(
        configs: &[crate::dap::configs::DebugConfig],
        compounds: &[crate::dap::configs::Compound],
    ) -> Vec<(crate::widgets::list_picker::ListRow, String)> {
        use crate::widgets::list_picker::ListRow;
        // Configurations and compounds are ONE list to sort, which is what
        // VS Code does: a config and a compound can name the same
        // `presentation.group`, and sorting them separately would split that
        // group in two no matter what the file asked for (#318).
        //
        // Every id is built BEFORE the sort, from `enumerate` over the full
        // unsorted list, so `compound:{i}` and `{i}` keep naming the same
        // entries however the rows move. Indexing the sorted sequence would
        // launch a different configuration than the row says as soon as any
        // entry declares a `presentation`.
        let entries: Vec<(ListRow, Option<crate::dap::configs::Presentation>, String)> = configs
            .iter()
            .enumerate()
            .map(|(i, c)| {
                (
                    ListRow {
                        id: i.to_string(),
                        label: format!("{} — {} · {}", c.name, c.type_name, c.source),
                    },
                    c.presentation.clone(),
                    c.name.clone(),
                )
            })
            // Compounds are listed so a workspace's own launch.json is
            // reflected honestly. Selecting one LAUNCHES it when it names a
            // single configuration and carries no key croft cannot honour;
            // otherwise it reports what is missing (#310) rather than
            // launching a subset, which would debug something other than what
            // was asked for.
            .chain(compounds.iter().enumerate().map(|(i, c)| {
                (
                    ListRow {
                        id: format!("compound:{i}"),
                        label: format!(
                            "{} — compound of {}",
                            c.name,
                            c.configurations.join(", ")
                        ),
                    },
                    c.presentation.clone(),
                    c.name.clone(),
                )
            }))
            .collect();
        crate::dap::configs::visible_and_sorted(entries, |(_, p, _)| p.as_ref())
            .into_iter()
            .map(|(row, _, name)| (row, name))
            .collect()
    }

    /// 同步当前选中的配置/compound 到空状态的主按钮文案、配置行与内嵌列表高亮。
    pub(in crate::app) fn sync_run_debug_selection_highlight(&mut self) {
        let selected = self
            .selected_debug_compound
            .clone()
            .or_else(|| self.selected_debug_config.clone());
        for entry in &mut self.run_debug.config_entries {
            entry.selected = selected.as_deref() == Some(entry.name.as_str());
        }
        self.run_debug.selected_config = selected;
    }

    /// 选中并启动一行 Debug Configuration：配置选择器确认与 Run and Debug
    /// 空状态内嵌列表点击共用。`compound:{i}` 是 compound 索引，`{i}` 是
    /// 配置索引，`active` 回到活动文件，`add` 打开添加表单。
    pub(in crate::app) fn apply_debug_config_row(&mut self, id: &str) {
        if let Some(idx) = id.strip_prefix("compound:") {
            // Index the row straight through rather than round-tripping via
            // the name. `discover_compounds` dedupes by name, so a lookup
            // would find the same element today — but it asks a weaker
            // question than the one the row already answers, and it made the
            // not-found arm unreachable-but-present.
            let found = idx
                .parse::<usize>()
                .ok()
                .and_then(|i| self.debug.compounds.get(i));
            if let Some(compound) = found.cloned() {
                self.selected_debug_config = None;
                self.selected_debug_compound = Some(compound.name.clone());
                self.debug_target_explicit = true;
                self.refresh_run_debug_metadata();
                self.launch_with_unsaved_saved(|app| app.launch_compound(&compound));
            }
        } else if id == "add" {
            self.open_add_debug_config();
        } else if id == "active" {
            self.selected_debug_config = None;
            self.selected_debug_compound = None;
            self.debug_target_explicit = true;
            self.refresh_run_debug_metadata();
            self.start_selected_debug();
        } else if let Some(cfg) = id
            .parse::<usize>()
            .ok()
            .and_then(|i| self.debug.configs.get(i))
            .cloned()
        {
            self.selected_debug_config = Some(cfg.name.clone());
            self.selected_debug_compound = None;
            self.debug_target_explicit = true;
            self.refresh_run_debug_metadata();
            self.launch_with_unsaved_saved(|app| app.launch_debug_config(&cfg));
        }
    }

    /// Debug: Add Configuration… (#250): the native form for a launch.json
    /// entry, one step at a time, written to `.croft/launch.json` at the end.
    /// Starts with the adapter.
    pub fn open_add_debug_config(&mut self) {
        use crate::widgets::list_picker::{ListPicker, ListPurpose, ListRow};
        self.debug.config_draft = None;
        let rows = crate::dap::configs::DRAFT_TYPES
            .iter()
            .map(|(id, label)| ListRow {
                id: (*id).to_string(),
                label: (*label).to_string(),
            })
            .collect();
        self.open_list_picker(
            ListPicker::new(
                ListPurpose::DebugConfigType,
                "Add Configuration: Debugger",
                rows,
            ),
            "",
        );
    }

    /// Ask for `field` of the draft, seeded with `retry` (a value just
    /// refused) or the field's default; `None` means the draft is complete,
    /// so write it.
    pub(in crate::app) fn prompt_debug_config_field(
        &mut self,
        field: Option<crate::dap::configs::DraftField>,
        retry: Option<&str>,
    ) {
        use crate::widgets::input_prompt::{InputPrompt, InputPurpose};
        let Some(draft) = self.debug.config_draft.as_ref() else {
            return;
        };
        let Some(field) = field else {
            self.finish_debug_config_draft();
            return;
        };
        let (title, hint, seed) = draft.prompt(field);
        let mut prompt = InputPrompt::new(InputPurpose::DebugConfigField { field }, title, hint)
            .with_value(retry.map_or(seed, str::to_string));
        if crate::dap::configs::ConfigDraft::optional(field) {
            prompt = prompt.allowing_blank();
        }
        self.open_input_prompt(prompt);
    }

    /// Take a field's value: on to the next field, or back to this one with
    /// the reason when it does not fit.
    pub(in crate::app) fn submit_debug_config_field(
        &mut self,
        field: crate::dap::configs::DraftField,
        value: &str,
    ) {
        let Some(draft) = self.debug.config_draft.as_mut() else {
            return;
        };
        match draft.set(field, value) {
            Ok(()) => {
                let next = draft.next_field(Some(field));
                self.prompt_debug_config_field(next, None);
            }
            Err(why) => {
                self.status = why;
                self.prompt_debug_config_field(Some(field), Some(value));
            }
        }
    }

    /// Write the finished draft to `.croft/launch.json` and pick up the file
    /// again, so the new configuration is in the picker and F5 at once.
    pub(in crate::app) fn finish_debug_config_draft(&mut self) {
        let Some(draft) = self.debug.config_draft.take() else {
            return;
        };
        let root = self.active_workspace_root();
        match crate::dap::configs::add_to_croft_launch_json(&root, &draft) {
            Ok(_) => {
                self.selected_debug_config = Some(draft.name.clone());
                self.selected_debug_compound = None;
                self.debug_target_explicit = true;
                // 重新发现配置：新条目立即出现在空状态内嵌列表和选择器里，
                // 并高亮刚添加的配置。
                self.refresh_run_debug_metadata();
                self.status = format!(
                    "Added \"{}\" to .croft/launch.json and selected it; F5 starts it",
                    draft.name
                );
            }
            Err(why) => self.status = why,
        }
    }

    /// Debug: Select and Start Debugging — the launch.json configurations
    /// plus the synthesized zero-config entry.
    pub fn open_debug_config_picker(&mut self) {
        use crate::widgets::list_picker::{ListPicker, ListPurpose, ListRow};
        let root = self.active_workspace_root();
        self.debug.configs = crate::dap::configs::discover_configs(&root);
        self.debug.compounds = crate::dap::configs::discover_compounds(&root);
        let mut rows = vec![ListRow {
            id: String::from("active"),
            label: String::from("Debug active file — no configuration"),
        }];
        rows.extend(
            Self::visible_debug_config_rows(&self.debug.configs, &self.debug.compounds)
                .into_iter()
                .map(|(row, _)| row),
        );
        rows.push(ListRow {
            id: String::from("add"),
            label: String::from("Add Configuration…"),
        });
        self.open_list_picker(
            ListPicker::new(ListPurpose::DebugConfig, "Debug Configuration", rows),
            "No debug configurations (.croft/launch.json or .vscode/launch.json)",
        );
    }
}
