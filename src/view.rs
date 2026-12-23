//! 阿瓦隆视角裁剪。真人界面与 AI 共用公开局面、认人信息和行动资格。

use crate::{
    cards::{Role, quests},
    discussion::{Hand, ROUNDS},
    state::{Board, Stage},
};
use alloc::{collections::BTreeMap, format, string::String, vec, vec::Vec};
use plugin_sdk::abi::*;
use serde_json::{Value, json};

impl Board {
    pub fn summary(&self) -> String {
        let leader = self.seat_label(self.leader_id());
        match self.stage {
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
                "初选队伍为{}。从队长起依次发言、点名质询或过麦。",
                self.seat_list(&self.team)
            ),
            Stage::Raising => format!(
                "第 {}/{ROUNDS} 轮举手。请同时选择，收齐后公布顺序。全桌还可发言 {} 次。",
                self.discussion.round,
                self.remaining()
            ),
            Stage::Debate => {
                let order = self
                    .discussion
                    .queue
                    .iter()
                    .filter_map(|id| self.seats.iter().find(|p| p.actor_id == *id))
                    .map(|p| format!("{}号", p.seat_no))
                    .collect::<Vec<_>>()
                    .join(" → ");
                format!(
                    "第 {} 轮辩论，还可发言 {} 次。{order}",
                    self.discussion.round,
                    self.remaining()
                )
            }
            Stage::Reply => format!(
                "请回应{}的质询，限 200 字，可过麦。",
                self.seat_label(self.discussion.last.as_deref().unwrap_or_default())
            ),
            Stage::Finalize if self.discussion.summarized => {
                format!("{leader} 已总结，请确认原队或重新选人。")
            }
            Stage::Finalize => format!("{leader} 可先总结一次，再确认原队或重新选人。"),
            Stage::TeamVote => format!(
                "最终队伍为{}。全员密投，平票否决。",
                self.seat_list(&self.team)
            ),
            Stage::Quest => format!(
                "远征队秘密交牌，至少 {} 张失败牌才会失败。",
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

    /// 举手阶段不投影已提交人数及选择，以免打断并行决策。
    pub fn public_state(&self) -> Value {
        let mut public = json!({
            "summary": self.summary(), "lineup": self.lineup(), "quest_sizes": quests(self.seats.len()),
            "options": self.options, "leader_id": self.leader_id(), "team": self.team,
            "rejections": self.rejects, "fails_needed": self.fail_threshold(),
            "votes": self.votes,
            "missions": self.missions,
        });
        if matches!(
            self.stage,
            Stage::Council | Stage::Raising | Stage::Debate | Stage::Reply
        ) {
            let d = &self.discussion;
            public["discussion"] = json!({"round":d.round, "remaining":self.remaining(),
                "queue":d.queue, "last_speaker":d.last});
        }
        if self.stage == Stage::Finished {
            public["revealed_roles"] = json!(self.revealed());
            public["victory"] = json!(self.outcome);
            public["accused"] = json!(self.accused);
        }
        public
            .as_object_mut()
            .unwrap()
            .retain(|_, value| !value.is_null() && !value.as_array().is_some_and(|a| a.is_empty()));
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
        // 公开阵容只有牌种和数量，私有投影单独表达本席持有的身份与阵营。
        let mut data = json!({"role_id": format!("held:{}",role.id()), "role_name": format!("你的身份是{}",role.label()), "team_id": format!("member:{}",role.side()),
            "sight_label": role.sight_label(), "sightings": self.sightings(&viewer.viewer_id, role),
            "own_ballot": self.ballots.get(&viewer.viewer_id),
            "own_hand": self.discussion.hands.get(&viewer.viewer_id)});
        data.as_object_mut().unwrap().retain(|key, value| {
            !value.is_null()
                && !(matches!(key.as_str(), "sightings")
                    && value.as_array().is_some_and(|a| a.is_empty()))
        });
        data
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
            if let Some(hand) = self.discussion.hands.get(&viewer.viewer_id) {
                entries.push(SecretEntry {
                    label: "本轮举手".into(),
                    content: match hand {
                        Hand::Request => "已申请发言",
                        Hand::Decline => "本轮不发言",
                        Hand::Finish => "本次提名不再举手",
                    }
                    .into(),
                    asset_id: None,
                });
            }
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
        let table = self.table(&viewer, allowed);
        let collecting = matches!(self.stage, Stage::TeamVote | Stage::Quest);
        let stage_layout = if collecting || !self.votes.is_empty() {
            let mut panels = Vec::new();
            if collecting {
                panels.push(
                    item(StageComponent::NamedSandboxPanel {
                        panel_id: "ballot".into(),
                    })
                    .height(auto()),
                );
            }
            panels.push(
                item(StageComponent::NamedSandboxPanel {
                    panel_id: "chronicle".into(),
                })
                .height(auto()),
            );
            let sidebar = column(panels)
                .key("sidebar")
                .width(fr(1))
                .height(fill())
                .min_width(260)
                .max_width(380);
            layout(row([
                item(table).width(fr(2)).height(fill()).min_width(480),
                sidebar,
            ]))
        } else {
            layout(item(table))
        };
        let mut ui = vec![stage_layout];
        let actions = if allowed {
            self.offers(&viewer.viewer_id)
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

    pub fn choices(&self, actor: &str) -> &'static [(&'static str, &'static str)] {
        match self.stage {
            Stage::TeamVote => &[("approve", "赞成"), ("reject", "反对")],
            Stage::Quest if self.roles[actor].evil() => &[("success", "成功"), ("fail", "失败")],
            Stage::Quest => &[("success", "成功")],
            _ => &[],
        }
    }

    fn seat_options(&self, ids: &[String]) -> Vec<Value> {
        ids.iter()
            .map(|id| json!({"const": id, "title": self.seat_label(id)}))
            .collect()
    }

    fn target(
        &self,
        kind: &str,
        label: &str,
        field_title: &str,
        ids: Vec<String>,
        count: u32,
    ) -> AllowedAction {
        let options = self.seat_options(&ids);
        let (key, field) = if count == 1 {
            (
                "target_id",
                json!({"title": field_title, "type": "string", "oneOf": options}),
            )
        } else {
            (
                "target_ids",
                json!({
                    "title": field_title,
                    "type": "array",
                    "items": {"type": "string", "oneOf": options},
                    "minItems": count,
                    "maxItems": count,
                    "uniqueItems": true
                }),
            )
        };
        offer(kind, label, key, field)
    }

    fn offers(&self, actor: &str) -> Vec<AllowedAction> {
        match self.stage {
            Stage::Propose | Stage::Finalize => {
                let ids = self.seats.iter().map(|p| p.actor_id.clone()).collect();
                let size = self.team_size() as u32;
                if self.stage == Stage::Propose {
                    return vec![self.target("propose", "提名远征队", "远征队员", ids, size)];
                }
                let mut actions = vec![
                    empty("confirm_team", "确认原队"),
                    self.target("revise_team", "改队并交付表决", "远征队员", ids, size),
                ];
                if !self.discussion.summarized {
                    actions.push(speech(self.stage));
                }
                actions
            }
            Stage::Raising => vec![
                empty("request_floor", "举手发言"),
                empty("decline_floor", "本轮不发言"),
                empty("finish_discussion", "本次不再举手"),
            ],
            Stage::Council | Stage::Debate | Stage::Reply => {
                let mut actions = vec![speech(self.stage), empty("pass", "过麦")];
                let ids = self.challenge_targets(actor);
                if !ids.is_empty() {
                    let mut challenge = self.target("challenge", "点名质询", "质询对象", ids, 1);
                    challenge.payload_schema["properties"]["content"] = content_schema(self.stage);
                    challenge.payload_schema["required"] = json!(["target_id", "content"]);
                    actions.push(challenge);
                }
                actions
            }
            Stage::TeamVote | Stage::Quest => {
                let (kind, label) = if self.stage == Stage::Quest {
                    ("mission", "交任务牌")
                } else {
                    ("vote", "交组队票")
                };
                let options: Vec<_> = self
                    .choices(actor)
                    .iter()
                    .map(|&(value, title)| json!({"const": value, "title": title}))
                    .collect();
                vec![offer(
                    kind,
                    label,
                    "choice",
                    json!({"title":"密封选票","type":"string","oneOf":options}),
                )]
            }
            Stage::Assassination => {
                let mut actions = Vec::new();
                if self.roles[actor] == Role::Assassin {
                    actions.push(self.target(
                        "assassinate",
                        "指认梅林",
                        "指认对象",
                        self.suspects(actor),
                        1,
                    ));
                }
                if !self.assassin_speakers.contains(actor) {
                    actions.push(speech(self.stage));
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

fn content_schema(stage: Stage) -> Value {
    json!({"title":"发言内容","type":"string","minLength":1,"maxLength":stage.speech_limit()})
}

fn speech(stage: Stage) -> AllowedAction {
    let label = match stage {
        Stage::Reply => "回应质询",
        Stage::Finalize => "队长总结",
        _ => "公开发言",
    };
    let mut action = offer("speak", label, "content", content_schema(stage));
    action.payload_schema["x-channel"] = json!("turn");
    action
}
