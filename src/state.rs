//! 阿瓦隆权威局面。保存席次、当前密封票与公开历史，统一计算行动资格、轮换和胜负。

use crate::cards::{Options, Role, fails_needed, quests};
use crate::discussion::Discussion;
use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::{String, ToString},
    vec::Vec,
};
use plugin_sdk::abi::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Stage {
    Propose,
    Council,
    Raising,
    Debate,
    Reply,
    Finalize,
    TeamVote,
    Quest,
    Assassination,
    Finished,
}

impl Stage {
    pub fn id(self) -> &'static str {
        match self {
            Self::Propose => "propose",
            Self::Council => "council",
            Self::Raising => "raising",
            Self::Debate => "debate",
            Self::Reply => "reply",
            Self::Finalize => "finalize",
            Self::TeamVote => "team_vote",
            Self::Quest => "quest",
            Self::Assassination => "assassination",
            Self::Finished => "finished",
        }
    }
}

/// 全员交票之后才生成这条带署名的表决记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct TeamVote {
    pub round: u32,
    pub attempt: usize,
    pub leader: String,
    pub team: Vec<String>,
    pub approvals: BTreeMap<String, bool>,
    pub passed: bool,
}

/// 任务牌离开票箱后只保存合计，无法按席位反查某一张失败牌。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct QuestResult {
    pub round: u32,
    pub team: Vec<String>,
    pub fails: usize,
    pub succeeded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Board {
    pub room: String,
    pub seats: Vec<PlayerSeatView>,
    pub options: Options,
    pub roles: BTreeMap<String, Role>,
    pub stage: Stage,
    pub round: u32,
    pub leader: usize,
    pub rejects: usize,
    pub team: Vec<String>,
    pub discussion: Discussion,
    pub assassin_speakers: BTreeSet<String>,
    pub ballots: BTreeMap<String, bool>,
    pub votes: Vec<TeamVote>,
    pub missions: Vec<QuestResult>,
    pub outcome: Option<VictoryResult>,
    pub accused: Option<String>,
}

impl Board {
    pub fn new(room: String, mut players: Vec<RoomPlayer>) -> Result<Self, AbiError> {
        players.retain(|p| p.player_type != PlayerType::Gm);
        players.sort_unstable_by_key(|p| p.seat_no);
        let ids: BTreeSet<_> = players.iter().map(|p| p.id.as_str()).collect();
        if !(5..=10).contains(&players.len())
            || ids.len() != players.len()
            || players.windows(2).any(|p| p[0].seat_no == p[1].seat_no)
            || players.iter().any(|p| {
                p.seat_no == 0
                    || p.id.trim().is_empty()
                    || p.display_name.trim().is_empty()
                    || p.player_type == PlayerType::Npc
            })
        {
            return Err(AbiError::new(
                "invalid_players",
                "需要 5–10 个参战席位。座号须为不同正数，标识须唯一，标识和昵称均须非空。",
            ));
        }
        let seats = players
            .into_iter()
            .map(|p| PlayerSeatView {
                actor_id: p.id,
                display_name: p.display_name,
                seat_no: p.seat_no,
            })
            .collect();
        Ok(Self {
            room,
            seats,
            options: Options::default(),
            roles: BTreeMap::new(),
            stage: Stage::Propose,
            round: 1,
            leader: 0,
            rejects: 0,
            team: Vec::new(),
            discussion: Discussion::default(),
            assassin_speakers: BTreeSet::new(),
            ballots: BTreeMap::new(),
            votes: Vec::new(),
            missions: Vec::new(),
            outcome: None,
            accused: None,
        })
    }

    pub fn decode(data: Value) -> Result<Self, AbiError> {
        serde_json::from_value(data).map_err(|e| AbiError::new("invalid_state", e.to_string()))
    }

    pub fn encode(&self) -> Result<Value, AbiError> {
        serde_json::to_value(self).map_err(|e| AbiError::new("state_encode", e.to_string()))
    }

    pub fn leader_id(&self) -> &str {
        &self.seats[self.leader].actor_id
    }

    pub fn seat_label(&self, id: &str) -> String {
        self.seats
            .iter()
            .find(|p| p.actor_id == id)
            .map(|p| format!("{}号 {}", p.seat_no, p.display_name))
            .unwrap_or_else(|| id.into())
    }

    pub fn team_size(&self) -> usize {
        quests(self.seats.len())[self.round as usize - 1]
    }

    pub fn fail_threshold(&self) -> usize {
        fails_needed(self.seats.len(), self.round)
    }

    pub fn phase(&self) -> Phase {
        let actor = match self.stage {
            Stage::Propose | Stage::Finalize => Some(self.leader_id()),
            Stage::Council | Stage::Debate => self.discussion.queue.front().map(String::as_str),
            Stage::Reply => self.discussion.respondent.as_deref(),
            _ => None,
        };
        Phase {
            name: self.stage.id().into(),
            round_num: self.round,
            floor_mode: if actor.is_some() {
                FloorMode::Sequential
            } else {
                FloorMode::Concurrent
            },
            active_speaker_id: actor.map(Into::into),
        }
    }

    pub fn may_act(&self, actor: &str) -> bool {
        if let Some(speaker) = self.phase().active_speaker_id {
            return speaker == actor;
        }
        let Some(role) = self.roles.get(actor) else {
            return false;
        };
        match self.stage {
            Stage::Raising => self.discussion.waiting_for(actor),
            Stage::TeamVote => !self.ballots.contains_key(actor),
            Stage::Quest => {
                self.team.iter().any(|id| id == actor) && !self.ballots.contains_key(actor)
            }
            Stage::Assassination => {
                *role == Role::Assassin || (role.evil() && !self.assassin_speakers.contains(actor))
            }
            _ => false,
        }
    }

    /// 本人的夜间认人结果按固定座号列出，避免按梅林和莫甘娜的身份顺序泄密。
    pub fn sightings(&self, actor: &str, role: Role) -> Vec<String> {
        self.seats
            .iter()
            .filter(|p| p.actor_id != actor && role.sees(self.roles[&p.actor_id]))
            .map(|p| p.actor_id.clone())
            .collect()
    }

    /// 指认候选只扣除刺客自己和其已经认识的同伴，点选列表也受认人规则约束。
    pub fn suspects(&self, actor: &str) -> Vec<String> {
        self.seats
            .iter()
            .filter(|p| p.actor_id != actor && !Role::Assassin.sees(self.roles[&p.actor_id]))
            .map(|p| p.actor_id.clone())
            .collect()
    }

    pub fn next_leader(&mut self) {
        self.leader = (self.leader + 1) % self.seats.len();
        self.team.clear();
        self.discussion = Discussion::default();
        self.stage = Stage::Propose;
    }

    pub fn finish(&mut self, evil: bool, reason: &str, summary: &str) {
        self.stage = Stage::Finished;
        self.outcome = Some(VictoryResult {
            winning_teams: alloc::vec![if evil { "evil" } else { "good" }.into()],
            winner_ids: self
                .seats
                .iter()
                .filter(|p| self.roles[&p.actor_id].evil() == evil)
                .map(|p| p.actor_id.clone())
                .collect(),
            reason: reason.into(),
            summary: summary.into(),
        });
    }
}
