//! 每次提名独立议事。举手收齐前仅本人可见，发言顺序由座次决定，与提交速度无关。

use crate::{
    actions::{personal_event, public_event},
    state::{Board, Stage},
};
use alloc::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    string::String,
    vec::Vec,
};
use plugin_sdk::abi::NewEvent;
use serde::{Deserialize, Serialize};
use serde_json::json;

pub(super) const ROUNDS: usize = 2;
const MAX_CHALLENGES: usize = 2;
const MAX_REPLIES: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Hand {
    Request,
    Decline,
    Finish,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct Discussion {
    // 第 0 轮是全员首轮，之后每轮每席至多入队一次。
    pub round: usize,
    pub queue: VecDeque<String>,
    pub respondent: Option<String>,
    pub last: Option<String>,
    pub used: usize,
    pub summarized: bool,
    pub hands: BTreeMap<String, Hand>,
    finished: BTreeSet<String>,
    challenges: BTreeMap<String, usize>,
    replies: BTreeMap<String, usize>,
}

impl Discussion {
    pub fn waiting_for(&self, actor: &str) -> bool {
        !self.finished.contains(actor) && !self.hands.contains_key(actor)
    }
}

impl Board {
    pub fn begin_council(&mut self) {
        self.stage = Stage::Council;
        self.discussion = Discussion {
            queue: self
                .seats
                .iter()
                .cycle()
                .skip(self.leader)
                .take(self.seats.len())
                .map(|p| p.actor_id.clone())
                .collect(),
            ..Discussion::default()
        };
    }

    pub fn remaining(&self) -> usize {
        (self.seats.len() * 3)
            .div_ceil(2)
            .saturating_sub(self.discussion.used)
    }

    /// 质询要给回应预留一个名额。首轮常规发言不计入全桌限额。
    pub fn challenge_targets(&self, actor: &str) -> Vec<String> {
        let d = &self.discussion;
        if !matches!(self.stage, Stage::Council | Stage::Debate)
            || self.remaining() <= usize::from(self.stage == Stage::Debate)
            || d.challenges.get(actor).copied().unwrap_or(0) >= MAX_CHALLENGES
        {
            return Vec::new();
        }
        self.seats
            .iter()
            .filter(|seat| {
                seat.actor_id != actor
                    && d.replies.get(&seat.actor_id).copied().unwrap_or(0) < MAX_REPLIES
            })
            .map(|seat| seat.actor_id.clone())
            .collect()
    }

    pub fn collect_hand(&mut self, actor: &str, hand: Hand, events: &mut Vec<NewEvent>) {
        let d = &mut self.discussion;
        d.hands.insert(actor.into(), hand);
        events.push(personal_event(
            "hand_receipt",
            actor,
            json!({"choice":hand}),
        ));
        if self.seats.iter().any(|seat| d.waiting_for(&seat.actor_id)) {
            return;
        }
        // 从上一位发言者的下家开始。无人发言时按队长起始的座次排队。
        let start = self
            .seats
            .iter()
            .position(|p| Some(&p.actor_id) == d.last.as_ref())
            .map_or(self.leader, |i| i + 1);
        for seat in self.seats.iter().cycle().skip(start).take(self.seats.len()) {
            let id = &seat.actor_id;
            match d.hands.get(id) {
                Some(Hand::Request) => d.queue.push_back(id.clone()),
                Some(Hand::Finish) => {
                    d.finished.insert(id.clone());
                }
                _ => {}
            }
        }
        d.hands.clear();
        if d.queue.is_empty() || (d.queue.len() == 1 && d.queue.front() == d.last.as_ref()) {
            d.queue.clear();
            self.stage = Stage::Finalize;
        } else {
            self.stage = Stage::Debate;
            events.push(public_event(
                "debate_opened",
                None,
                json!({"round":d.round, "queue":d.queue}),
            ));
        }
    }

    /// 质询暂停普通队列，回应完再续。过麦不消耗实际发言额度。
    pub fn advance_floor(&mut self, actor: &str, spoke: bool, target: Option<String>) {
        let d = &mut self.discussion;
        if spoke {
            d.last = Some(actor.into());
            if self.stage != Stage::Council {
                d.used += 1;
            }
        }
        if self.stage == Stage::Reply {
            d.respondent = None;
            if spoke {
                *d.replies.entry(actor.into()).or_default() += 1;
            }
        } else {
            d.queue.pop_front();
            if let Some(target) = target {
                *d.challenges.entry(actor.into()).or_default() += 1;
                d.respondent = Some(target);
                self.stage = Stage::Reply;
                return;
            }
        }
        // 保留所有人的首轮机会。自由辩论中刚回应过的席位让后面的玩家先说。
        if d.round == 0 && !d.queue.is_empty() {
            self.stage = Stage::Council;
            return;
        }
        if !d.queue.is_empty() && d.queue.front() == d.last.as_ref() {
            d.queue.rotate_left(1);
            if d.queue.len() == 1 {
                d.queue.clear();
            }
        }
        if self.remaining() == 0 {
            self.discussion.queue.clear();
            self.stage = Stage::Finalize;
        } else if !self.discussion.queue.is_empty() {
            self.stage = Stage::Debate;
        } else if self.discussion.round < ROUNDS
            && self.seats.iter().any(|p| {
                self.discussion.waiting_for(&p.actor_id)
                    && Some(&p.actor_id) != self.discussion.last.as_ref()
            })
        {
            self.discussion.round += 1;
            self.stage = Stage::Raising;
        } else {
            self.stage = Stage::Finalize;
        }
    }
}
