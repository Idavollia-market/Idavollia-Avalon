//! 阿瓦隆视角裁剪。真人界面与 AI 共用公开局面、认人信息和行动资格。

use crate::{
    actions::MAX_SPEECH,
    cards::{Role, Switch, good_count, quests},
    state::{Board, Stage},
};
use alloc::{collections::BTreeMap, format, string::String, vec, vec::Vec};
use plugin_sdk::abi::*;
use serde_json::{Value, json};

impl Board {
    pub fn summary(&self) -> String {
        let leader = self.seat_label(self.leader_id());
        match self.stage {
            Stage::Setup => {
                let extras: Vec<_> = Switch::ALL
                    .into_iter()
                    .filter(|s| self.options.contains(*s))
                    .map(Switch::label)
                    .collect();
                format!(
                    "{} 人桌，{} 正义、{} 邪恶。{} 选定阵容后发牌。当前为梅林、刺客{}。",
                    self.seats.len(),
                    good_count(self.seats.len()),
                    self.seats.len() - good_count(self.seats.len()),
                    leader,
                    if extras.is_empty() {
                        String::from("基础阵容")
                    } else {
                        format!("，另加{}", extras.join("、"))
                    }
                )
            }
            Stage::Propose if self.rejects == 0 => format!(
                "{} 提名 {} 名远征队员，可包含自己。",
                leader,
                self.team_size()
            ),
            Stage::Propose => format!(
                "{} 重新提名 {} 人。已连续否决 {} 次，第五次否决后邪恶获胜。",
                leader,
                self.team_size(),
                self.rejects
            ),
            Stage::Council => format!(
                "提名队伍：{}。从队长起依次发言，可直接过麦。",
                self.seat_list(&self.team)
            ),
            Stage::TeamVote => format!(
                "全员对 {} 的队伍投票。已密封 {}/{} 票，平票否决。",
                leader,
                self.ballots.len(),
                self.seats.len()
            ),
            Stage::Quest => format!(
                "远征队秘密交牌，已收 {}/{} 张。本次至少 {} 张失败牌才会失败。",
                self.ballots.len(),
                self.team.len(),
                self.fail_threshold()
            ),
            Stage::Assassination => {
                "已有三次任务成功。邪恶方可公开商议，刺客指认梅林后结算。".into()
            }
            Stage::Finished => self
                .outcome
                .as_ref()
                .map(|r| r.summary.clone())
                .unwrap_or_default(),
        }
    }

    pub fn seat_list(&self, ids: &[String]) -> String {
        ids.iter()
            .map(|id| self.seat_label(id))
            .collect::<Vec<_>>()
            .join("、")
    }

    fn lineup(&self) -> Vec<Value> {
        let mut counts = BTreeMap::new();
        for role in self.options.deck(self.seats.len()) {
            *counts
                .entry((role.id(), role.label(), role.side()))
                .or_insert(0u32) += 1;
        }
        counts.into_iter().map(|((id, name, side), count)| json!({"role_id":id,"name":name,"side":side,"count":count})).collect()
    }

    fn revealed(&self) -> BTreeMap<&str, &str> {
        self.roles
            .iter()
            .map(|(id, role)| (id.as_str(), role.label()))
            .collect()
    }

    /// 公共区只收录已经揭晓的表决与匿名任务结果。
    pub fn public_state(&self) -> Value {
        let mut public = json!({
            "summary": self.summary(), "lineup": self.lineup(), "quest_sizes": quests(self.seats.len()),
            "options": self.options, "leader_id": self.leader_id(), "team": self.team,
            "rejections": self.rejects, "fails_needed": self.fail_threshold(),
            "sealed_by": self.ballots.keys().collect::<Vec<_>>(), "votes": self.votes,
            "missions": self.missions, "speeches": self.speeches,
        });
        if self.stage == Stage::Finished {
            public["revealed_roles"] = json!(self.revealed());
            public["victory"] = json!(self.outcome);
            public["accused"] = json!(self.accused);
        }
        public
    }

    fn privileged(viewer: &ViewerContext) -> bool {
        matches!(
            viewer.access,
            ViewerAccess::GameMaster
                | ViewerAccess::AuthorizedSpectator
                | ViewerAccess::AuthorizedReplay
        )
    }

    fn role_for(&self, viewer: &ViewerContext) -> Option<Role> {
        if viewer.access != ViewerAccess::Player {
            return None;
        }
        self.roles.get(&viewer.viewer_id).copied()
    }

    /// 认人和本席回执同时用于界面与提示词，普通观战只能得到空对象。
    pub fn private_state(&self, viewer: &ViewerContext) -> Value {
        if Self::privileged(viewer) {
            return json!({"roles": self.revealed()});
        }
        let Some(role) = self.role_for(viewer) else {
            return json!({});
        };
        json!({"role_id": role.id(), "role_name": role.label(), "team_id": role.side(),
            "sight_label": role.sight_label(), "sightings": self.sightings(&viewer.viewer_id, role),
            "own_ballot": self.ballots.get(&viewer.viewer_id)})
    }

    fn drawer(&self, viewer: &ViewerContext) -> Option<UiDirective> {
        if self.roles.is_empty() {
            return None;
        }
        let privileged = Self::privileged(viewer);
        let entries = if privileged {
            self.seats
                .iter()
                .map(|p| {
                    let role = self.roles[&p.actor_id];
                    SecretEntry {
                        label: self.seat_label(&p.actor_id),
                        content: format!("{} · {}", role.side_label(), role.label()),
                        asset_id: Some(role.artwork()),
                    }
                })
                .collect()
        } else {
            let role = self.role_for(viewer)?;
            let sightings = self.sightings(&viewer.viewer_id, role);
            let mut entries = vec![SecretEntry {
                label: "我的身份".into(),
                content: format!("{} · {}", role.side_label(), role.label()),
                asset_id: Some(role.artwork()),
            }];
            entries.push(SecretEntry {
                label: "开局认人".into(),
                content: if sightings.is_empty() {
                    role.sight_label().into()
                } else {
                    format!("{}：{}", role.sight_label(), self.seat_list(&sightings))
                },
                asset_id: None,
            });
            if let Some(&yes) = self.ballots.get(&viewer.viewer_id) {
                let selection = match (self.stage, yes) {
                    (Stage::Quest, true) => "成功",
                    (Stage::Quest, false) => "失败",
                    (_, true) => "赞成",
                    (_, false) => "反对",
                };
                entries.push(SecretEntry {
                    label: "我的密封票".into(),
                    content: selection.into(),
                    asset_id: None,
                });
            }
            entries
        };
        Some(UiDirective::SecretDrawer {
            entries,
            press_to_reveal: !privileged,
        })
    }

    pub fn project(&self, viewer: ViewerContext) -> ProjectedView {
        let allowed = viewer.access == ViewerAccess::Player && self.may_act(&viewer.viewer_id);
        let mut ui = vec![self.table(&viewer, allowed)];
        let collecting = matches!(self.stage, Stage::TeamVote | Stage::Quest);
        if collecting || !self.votes.is_empty() {
            let mut children = vec![UiDirective::NamedSandboxPanel {
                panel_id: "chronicle".into(),
            }];
            if collecting {
                children.push(UiDirective::NamedSandboxPanel {
                    panel_id: "ballot".into(),
                });
            }
            children.push(UiDirective::ActionBar);
            ui.push(UiDirective::Row { children });
        } else {
            ui.push(UiDirective::ActionBar);
        }
        let actions = if allowed {
            self.offers(&viewer.viewer_id, &mut ui)
        } else {
            Vec::new()
        };
        if let Some(drawer) = self.drawer(&viewer) {
            ui.push(drawer);
        }
        let phase = self.phase();
        ProjectedView {
            room_id: self.room.clone(),
            viewer_id: viewer.viewer_id.clone(),
            phase: phase.name,
            phase_seq: 0,
            round_num: self.round,
            floor_mode: phase.floor_mode,
            active_speaker_id: phase.active_speaker_id,
            players: self.seats.clone(),
            public_state: self.public_state(),
            private_state: self.private_state(&viewer),
            allowed_actions: actions,
            ui_directives: ui,
        }
    }

    pub fn context(&self, viewer: &ViewerContext) -> Value {
        json!({"viewer_id": viewer.viewer_id, "players": self.seats, "phase": self.stage.id(),
            "round_num": self.round, "public_state": self.public_state(), "private_state": self.private_state(viewer)})
    }

    pub fn switches(&self) -> Vec<Switch> {
        Switch::ALL
            .into_iter()
            .filter(|&s| self.options.toggled(s).fits(self.seats.len()))
            .collect()
    }

    pub fn choices(&self, actor: &str) -> &'static [(&'static str, &'static str)] {
        match self.stage {
            Stage::TeamVote => &[("approve", "赞成"), ("reject", "反对")],
            Stage::Quest if self.roles[actor].evil() => &[("success", "成功"), ("fail", "失败")],
            Stage::Quest => &[("success", "成功")],
            _ => &[],
        }
    }

    fn offers(&self, actor: &str, ui: &mut Vec<UiDirective>) -> Vec<AllowedAction> {
        match self.stage {
            Stage::Setup => vec![
                empty("deal", "按此阵容发牌"),
                offer(
                    "configure",
                    "调整特殊角色",
                    "option",
                    json!({"title":"角色开关","enum": self.switches()}),
                ),
            ],
            Stage::Propose => {
                let ids = self.seats.iter().map(|p| p.actor_id.clone()).collect();
                vec![target(
                    ui,
                    "propose",
                    "提名远征队",
                    ids,
                    self.team_size() as u32,
                )]
            }
            Stage::Council => vec![speech(), empty("pass", "过麦")],
            Stage::TeamVote | Stage::Quest => {
                let (kind, label) = if self.stage == Stage::Quest {
                    ("mission", "交任务牌")
                } else {
                    ("vote", "交组队票")
                };
                let values: Vec<_> = self.choices(actor).iter().map(|c| c.0).collect();
                vec![offer(
                    kind,
                    label,
                    "choice",
                    json!({"title":"密封选票","type":"string","enum":values}),
                )]
            }
            Stage::Assassination => {
                let mut actions = Vec::new();
                if self.roles[actor] == Role::Assassin {
                    actions.push(target(
                        ui,
                        "assassinate",
                        "指认梅林",
                        self.suspects(actor),
                        1,
                    ));
                }
                if !self.speeches.iter().any(|s| s.actor_id == actor) {
                    actions.push(speech());
                }
                actions
            }
            Stage::Finished => Vec::new(),
        }
    }
}

fn empty(kind: &str, label: &str) -> AllowedAction {
    AllowedAction {
        action_type: kind.into(),
        label: label.into(),
        payload_schema: json!({"type":"object","properties":{},"additionalProperties":false}),
    }
}

fn offer(kind: &str, label: &str, key: &str, field: Value) -> AllowedAction {
    AllowedAction {
        action_type: kind.into(),
        label: label.into(),
        payload_schema: json!({"type":"object","properties":{(key):field},"required":[key],"additionalProperties":false}),
    }
}

fn speech() -> AllowedAction {
    let mut action = offer(
        "speak",
        "公开发言",
        "content",
        json!({"title":"发言内容","type":"string","minLength":1,"maxLength":MAX_SPEECH}),
    );
    action.payload_schema["x-channel"] = json!("public");
    action
}

fn target(
    ui: &mut Vec<UiDirective>,
    kind: &str,
    label: &str,
    ids: Vec<String>,
    count: u32,
) -> AllowedAction {
    let (key, field) = if count == 1 {
        ("target_id", json!({"type":"string","enum":ids}))
    } else {
        (
            "target_ids",
            json!({"type":"array","items":{"type":"string","enum":ids},"minItems":count,"maxItems":count,"uniqueItems":true}),
        )
    };
    ui.push(UiDirective::TargetSelector {
        action_type: kind.into(),
        target_ids: ids,
        min_targets: count,
        max_targets: count,
        confirm: true,
    });
    offer(kind, label, key, field)
}
