//! 阿瓦隆动作裁决。校验提名与密封票，在收齐之后分别公开署名票型或匿名任务总数。

use crate::{
    cards::{Role, Switch},
    discussion::Hand,
    state::{Board, QuestResult, Stage, TeamVote},
};
use alloc::{collections::BTreeSet, format, string::String, vec, vec::Vec};
use plugin_sdk::{PluginRng, abi::*};
use serde_json::{Value, json};

pub(super) const MAX_SPEECH: usize = 300;
pub(super) const MAX_REPLY: usize = 200;

impl Stage {
    pub fn speech_limit(self) -> usize {
        match self {
            Self::Reply => MAX_REPLY,
            Self::Assassination => 400,
            _ => MAX_SPEECH,
        }
    }
}

fn speech_text(value: &Value, stage: Stage) -> Result<String, &'static str> {
    let content = value.as_str().unwrap_or("").trim();
    if content.is_empty() || content.chars().count() > stage.speech_limit() {
        return Err("请填写非空正文，且不要超过本次发言的字数上限。");
    }
    Ok(content.into())
}

#[derive(Debug)]
pub(super) enum Action {
    Propose(Vec<String>),
    Finalize(Option<Vec<String>>),
    Hand(Hand),
    Speak(String, Option<String>),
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

pub(super) fn personal_event(kind: &str, actor: &str, payload: Value) -> NewEvent {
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
            (Stage::Propose, "propose") | (Stage::Finalize, "revise_team") => {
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
                if self.stage == Stage::Propose {
                    Ok(Action::Propose(team))
                } else {
                    Ok(Action::Finalize(Some(team)))
                }
            }
            (Stage::Finalize, "confirm_team") if payload.is_empty() => Ok(Action::Finalize(None)),
            (Stage::Raising, kind) if payload.is_empty() => match kind {
                "request_floor" => Ok(Action::Hand(Hand::Request)),
                "decline_floor" => Ok(Action::Hand(Hand::Decline)),
                "finish_discussion" => Ok(Action::Hand(Hand::Finish)),
                _ => Err("请选择举手、暂不发言或结束举手。"),
            },
            (Stage::Council | Stage::Debate | Stage::Reply, "pass") if payload.is_empty() => {
                Ok(Action::Pass)
            }
            (Stage::Council | Stage::Debate, "challenge") if payload.len() == 2 => {
                let id = payload
                    .get("target_id")
                    .and_then(Value::as_str)
                    .ok_or("请点名一名玩家。")?;
                if !self.challenge_targets(actor).iter().any(|t| t == id) {
                    return Err("请选择仍可回应的其他席位，并确认还有质询和回应名额。");
                }
                let text = speech_text(payload.get("content").ok_or("请填写质询。")?, self.stage)?;
                Ok(Action::Speak(text, Some(id.into())))
            }
            (
                Stage::Council
                | Stage::Debate
                | Stage::Reply
                | Stage::Finalize
                | Stage::Assassination,
                "speak",
            ) => {
                if self.stage == Stage::Assassination && self.assassin_speakers.contains(actor) {
                    return Err("本席已经参与过终局商议。");
                }
                if self.stage == Stage::Finalize && self.discussion.summarized {
                    return Err("已经总结过，请确认或调整队伍。");
                }
                Ok(Action::Speak(
                    speech_text(field("content")?, self.stage)?,
                    None,
                ))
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
            Stage::Council | Stage::Debate | Stage::Reply => ("pass", json!({})),
            Stage::Raising => ("decline_floor", json!({})),
            Stage::Finalize => ("confirm_team", json!({})),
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

    /// 在生成任何玩家投影前完成公开阵容校验与私密发牌。
    pub fn deal(
        &mut self,
        config: Value,
        rng: &mut impl PluginRng,
        events: &mut Vec<NewEvent>,
    ) -> Result<(), AbiError> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Config {
            #[serde(default)]
            roles: Vec<Switch>,
        }
        let config: Config = serde_json::from_value(config)
            .map_err(|_| AbiError::new("invalid_config", "可选身份配置无效"))?;
        for choice in config.roles {
            if self.options.contains(choice) {
                return Err(AbiError::new("invalid_config", "可选身份不能重复"));
            }
            self.options = self.options.toggled(choice);
        }
        if !self.options.fits(self.seats.len()) {
            return Err(AbiError::new("invalid_config", "所选身份超过当前人数上限"));
        }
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
            events.push(personal_event("role_dealt", id, json!({"role_id": format!("held:{}",role.id()), "team_id": format!("member:{}",role.side()), "sightings": self.sightings(id, role)})));
        }
        Ok(())
    }

    pub fn apply(&mut self, actor: &str, action: Action) -> Vec<NewEvent> {
        let mut events = Vec::new();
        match action {
            Action::Propose(team) => {
                self.team = team;
                self.begin_council();
                events.push(public_event(
                    "team_proposed",
                    Some(actor),
                    json!({"round": self.round, "team": self.team}),
                ));
            }
            Action::Hand(hand) => self.collect_hand(actor, hand, &mut events),
            Action::Finalize(team) => {
                let kind = if let Some(team) = team {
                    self.team = team;
                    "team_revised"
                } else {
                    "team_confirmed"
                };
                self.stage = Stage::TeamVote;
                self.discussion = Default::default();
                events.push(public_event(kind, Some(actor), json!({"round":self.round, "team":self.team, "summary":format!("最终队伍为{}。", self.seat_list(&self.team))})));
            }
            Action::Speak(content, target) => {
                let payload = if let Some(id) = &target {
                    json!({"content": format!("质询{}：{content}", self.seat_label(id)), "target_id":id})
                } else {
                    json!({"content":content})
                };
                events.push(public_event("player_spoke", Some(actor), payload));
                match self.stage {
                    Stage::Assassination => {
                        self.assassin_speakers.insert(actor.into());
                    }
                    Stage::Finalize => self.discussion.summarized = true,
                    _ => self.advance_floor(actor, true, target),
                }
            }
            Action::Pass => {
                events.push(public_event("floor_passed", Some(actor), json!({})));
                self.advance_floor(actor, false, None);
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

    /// 回执及入箱演出仅通知本人，收齐后才公开结果。
    fn seal(&mut self, actor: &str, yes: bool, asset: &str, urn: &str, events: &mut Vec<NewEvent>) {
        self.ballots.insert(actor.into(), yes);
        events.push(personal_event(
            "ballot_receipt",
            actor,
            json!({"instance": hand_instance(actor, asset), "choice": yes}),
        ));
        events.push(personal_event("ballot_sealed", actor, json!({"urn": urn})));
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
            events.push(public_event("assassination_opened", None, json!({})));
        } else {
            self.round += 1;
            self.next_leader();
        }
    }
}
