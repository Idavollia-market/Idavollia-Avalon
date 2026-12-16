//! 阿瓦隆动作裁决。校验提名与密封票，在收齐之后分别公开署名票型或匿名任务总数。

use crate::{
    cards::{Role, Switch},
    state::{Board, QuestResult, Speech, Stage, TeamVote},
};
use alloc::{collections::BTreeSet, format, string::String, vec, vec::Vec};
use plugin_sdk::{PluginRng, abi::*};
use serde_json::{Value, json};

pub(super) const MAX_SPEECH: usize = 400;

#[derive(Debug)]
pub(super) enum Action {
    Configure(Switch),
    Deal,
    Propose(Vec<String>),
    Speak(String),
    Pass,
    Vote(bool),
    Mission(bool),
    Assassinate(String),
}

pub(super) fn public_event(kind: &str, actor: Option<&str>, payload: Value) -> NewEvent {
    NewEvent {
        event_type: kind.into(),
        actor_id: actor.map(Into::into),
        payload,
        visibility: VisibilityScope::Public,
    }
}

fn personal_event(kind: &str, actor: &str, payload: Value) -> NewEvent {
    NewEvent {
        visibility: VisibilityScope::Players {
            targets: vec![actor.into()],
        },
        ..public_event(kind, Some(actor), payload)
    }
}

pub(super) fn hand_instance(actor: &str, asset: &str) -> String {
    format!("hand:{actor}:{asset}")
}

impl Board {
    /// 席位、动作、字段与数量全部校验通过后才生成可执行的动作。
    pub fn parse(&self, actor: &str, action: &GameAction) -> Result<Action, &'static str> {
        if !self.may_act(actor) {
            return Err("当前席位没有此行动机会，或已经交票。");
        }
        let payload = action.payload.as_object().ok_or("动作参数须为对象。")?;
        let field = |key: &str| {
            payload
                .get(key)
                .filter(|_| payload.len() == 1)
                .ok_or("请只填写本动作指定的字段。")
        };
        match (self.stage, action.action_type.as_str()) {
            (Stage::Setup, "deal") if payload.is_empty() => Ok(Action::Deal),
            (Stage::Setup, "configure") => {
                let choice = serde_json::from_value(field("option")?.clone())
                    .map_err(|_| "请选择一种角色开关。")?;
                self.options
                    .toggled(choice)
                    .fits(self.seats.len())
                    .then_some(Action::Configure(choice))
                    .ok_or("本桌邪恶席位已满，请先移除一组角色。")
            }
            (Stage::Propose, "propose") => {
                let targets = field("target_ids")?
                    .as_array()
                    .ok_or("请在牌桌上点选队员。")?;
                let picked: BTreeSet<_> = targets.iter().filter_map(Value::as_str).collect();
                let team: Vec<_> = self
                    .seats
                    .iter()
                    .filter(|p| picked.contains(p.actor_id.as_str()))
                    .map(|p| p.actor_id.clone())
                    .collect();
                if targets.len() != self.team_size() || team.len() != targets.len() {
                    return Err("请按本次任务人数，选择互不重复的参战席位。");
                }
                Ok(Action::Propose(team))
            }
            (Stage::Council, "pass") if payload.is_empty() => Ok(Action::Pass),
            (Stage::Council | Stage::Assassination, "speak") => {
                if self.stage == Stage::Assassination
                    && self.speeches.iter().any(|s| s.actor_id == actor)
                {
                    return Err("本席已经参与过终局商议。");
                }
                let content = field("content")?.as_str().unwrap_or("").trim();
                if content.is_empty() || content.chars().count() > MAX_SPEECH {
                    return Err("请填写 1–400 字的公开发言。");
                }
                Ok(Action::Speak(content.into()))
            }
            (Stage::TeamVote, "vote") => match field("choice")?.as_str() {
                Some("approve") => Ok(Action::Vote(true)),
                Some("reject") => Ok(Action::Vote(false)),
                _ => Err("组队票只能选择赞成或反对。"),
            },
            (Stage::Quest, "mission") => match field("choice")?.as_str() {
                Some("success") => Ok(Action::Mission(true)),
                Some("fail") if self.roles[actor].evil() => Ok(Action::Mission(false)),
                _ => Err("请从本席可用的任务牌中选择。"),
            },
            (Stage::Assassination, "assassinate") if self.roles[actor] == Role::Assassin => {
                let target = field("target_id")?.as_str().ok_or("请指认一个席位。")?;
                self.suspects(actor)
                    .iter()
                    .any(|id| id == target)
                    .then(|| Action::Assassinate(target.into()))
                    .ok_or("请选择一名可能是梅林的席位。")
            }
            _ => Err("当前阶段不接受此动作或参数。"),
        }
    }

    /// 强制行动的超时选择只使用行动者有权掌握的信息。
    pub fn fallback(&self, actor: &str) -> Option<GameAction> {
        if !self.may_act(actor) {
            return None;
        }
        let (kind, payload) = match self.stage {
            Stage::Setup => ("deal", json!({})),
            Stage::Propose => {
                let team: Vec<_> = self
                    .seats
                    .iter()
                    .cycle()
                    .skip(self.leader)
                    .take(self.team_size())
                    .map(|p| &p.actor_id)
                    .collect();
                ("propose", json!({"target_ids": team}))
            }
            Stage::Council => ("pass", json!({})),
            Stage::TeamVote => ("vote", json!({"choice": "approve"})),
            Stage::Quest => ("mission", json!({"choice": "success"})),
            Stage::Assassination if self.roles[actor] == Role::Assassin => (
                "assassinate",
                json!({"target_id": self.suspects(actor).first()?}),
            ),
            _ => return None,
        };
        Some(GameAction {
            action_type: kind.into(),
            payload,
            client_req_id: None,
            expected_phase_seq: None,
        })
    }

    pub fn apply(
        &mut self,
        actor: &str,
        action: Action,
        rng: &mut impl PluginRng,
    ) -> Vec<NewEvent> {
        let mut events = Vec::new();
        match action {
            Action::Configure(choice) => {
                self.options = self.options.toggled(choice);
                events.push(public_event(
                    "roster_changed",
                    Some(actor),
                    json!({"option": choice, "enabled": self.options.contains(choice)}),
                ));
            }
            Action::Deal => {
                let mut roles = self.options.deck(self.seats.len());
                rng.shuffle(&mut roles);
                self.roles = self
                    .seats
                    .iter()
                    .zip(roles)
                    .map(|(p, role)| (p.actor_id.clone(), role))
                    .collect();
                self.leader = rng.gen_range_usize(0..self.seats.len());
                self.stage = Stage::Propose;
                events.push(public_event(
                    "expedition_started",
                    None,
                    json!({"leader": self.leader_id(), "options": self.options}),
                ));
                for seat in &self.seats {
                    let id = &seat.actor_id;
                    let role = self.roles[id];
                    events.push(personal_event("role_dealt", id, json!({"role_id": role.id(), "team_id": role.side(), "sightings": self.sightings(id, role)})));
                }
            }
            Action::Propose(team) => {
                self.team = team;
                self.stage = Stage::Council;
                self.spoken = 0;
                self.speeches.clear();
                events.push(public_event(
                    "team_proposed",
                    Some(actor),
                    json!({"round": self.round, "team": self.team}),
                ));
            }
            Action::Speak(content) => {
                events.push(public_event(
                    "player_spoke",
                    Some(actor),
                    json!({"content": content}),
                ));
                self.speeches.push(Speech {
                    actor_id: actor.into(),
                    content,
                });
                if self.stage == Stage::Council {
                    self.pass_floor();
                }
            }
            Action::Pass => {
                events.push(public_event("floor_passed", Some(actor), json!({})));
                self.pass_floor();
            }
            Action::Vote(approve) => {
                let asset = if approve { "approve" } else { "reject" };
                self.seal(actor, approve, asset, "team", &mut events);
                if self.ballots.len() == self.seats.len() {
                    self.reveal_votes(&mut events);
                }
            }
            Action::Mission(success) => {
                let asset = if success { "success" } else { "fail" };
                self.seal(actor, success, asset, "quest", &mut events);
                if self.ballots.len() == self.team.len() {
                    self.resolve_quest(&mut events);
                }
            }
            Action::Assassinate(target) => {
                let hit = self.roles[&target] == Role::Merlin;
                events.push(public_event(
                    "assassin_named",
                    Some(actor),
                    json!({"target_id": target, "hit": hit}),
                ));
                self.accused = Some(target);
                if hit {
                    self.finish(true, "merlin_found", "刺客指认了梅林，邪恶阵营获胜。");
                } else {
                    self.finish(
                        false,
                        "merlin_safe",
                        "三次任务成功，刺客未能指认梅林，正义阵营获胜。",
                    );
                }
            }
        }
        events
    }

    fn pass_floor(&mut self) {
        self.spoken += 1;
        if self.spoken == self.seats.len() {
            self.stage = Stage::TeamVote;
        }
    }

    /// 同一提交的明牌回执只给投票者；公开事件只有座号和票箱种类。
    fn seal(&mut self, actor: &str, yes: bool, asset: &str, urn: &str, events: &mut Vec<NewEvent>) {
        self.ballots.insert(actor.into(), yes);
        events.push(personal_event(
            "ballot_receipt",
            actor,
            json!({"instance": hand_instance(actor, asset), "choice": yes}),
        ));
        events.push(public_event(
            "ballot_sealed",
            Some(actor),
            json!({"urn": urn}),
        ));
    }

    fn reveal_votes(&mut self, events: &mut Vec<NewEvent>) {
        let passed = self.ballots.values().filter(|&&yes| yes).count() * 2 > self.seats.len();
        let record = TeamVote {
            round: self.round,
            attempt: self.rejects + 1,
            leader: self.leader_id().into(),
            team: self.team.clone(),
            approvals: core::mem::take(&mut self.ballots),
            passed,
        };
        events.push(public_event("team_revealed", None, json!(&record)));
        self.votes.push(record);
        if passed {
            self.rejects = 0;
            self.stage = Stage::Quest;
        } else {
            self.rejects += 1;
            if self.rejects == 5 {
                self.finish(
                    true,
                    "five_rejections",
                    "连续五次组队未通过，邪恶阵营获胜。",
                );
            } else {
                self.next_leader();
            }
        }
    }

    fn resolve_quest(&mut self, events: &mut Vec<NewEvent>) {
        let fails = self.ballots.values().filter(|&&success| !success).count();
        self.ballots.clear();
        let result = QuestResult {
            round: self.round,
            team: self.team.clone(),
            fails,
            succeeded: fails < self.fail_threshold(),
        };
        events.push(public_event("quest_resolved", None, json!(&result)));
        self.missions.push(result);
        let successes = self.missions.iter().filter(|q| q.succeeded).count();
        if self.missions.len() - successes == 3 {
            self.finish(true, "three_failed_quests", "三次任务失败，邪恶阵营获胜。");
        } else if successes == 3 {
            self.stage = Stage::Assassination;
            self.speeches.clear();
            events.push(public_event("assassination_opened", None, json!({})));
        } else {
            self.round += 1;
            self.next_leader();
        }
    }
}
