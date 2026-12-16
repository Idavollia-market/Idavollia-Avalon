//! 圆桌布局。远征路线展示各轮人数与公开记录，收票时聚焦本轮和本席可交的牌。

use crate::{
    actions::hand_instance,
    cards::{Switch, fails_needed, quests},
    state::{Board, Stage, TeamVote},
};
use alloc::{format, string::String, vec, vec::Vec};
use plugin_sdk::abi::*;
use serde_json::{Value, json};

impl Board {
    /// 根据当前阶段布桌，身份牌仅在终局向全桌翻开。
    pub fn table(&self, viewer: &ViewerContext, allowed: bool) -> UiDirective {
        let seats = self
            .seats
            .iter()
            .map(|p| self.table_seat(&p.actor_id))
            .collect();
        let n = self.seats.len();
        let board = card(&format!("board-{n}"), &format!("{n} 人远征人数与胜负条件"));
        let mut zones = vec![zone(
            "reference",
            TableSlot::Reference,
            "本局远征手册",
            vec![board],
        )];
        let collecting = matches!(self.stage, Stage::TeamVote | Stage::Quest);
        if self.stage == Stage::Setup && allowed {
            let cards = self
                .switches()
                .into_iter()
                .map(|s| self.switch_card(s))
                .collect();
            zones.push(zone("roster", TableSlot::Choices, "选配身份", cards));
        } else {
            let track = quests(n)
                .into_iter()
                .enumerate()
                .map(|(i, size)| ((i + 1) as u32, size))
                .filter(|&(round, _)| !collecting || round == self.round)
                .map(|(round, size)| self.quest_card(round, size))
                .collect();
            let wins = self.missions.iter().filter(|q| q.succeeded).count();
            let label = if collecting {
                format!("第 {} 次远征", self.round)
            } else if self.missions.is_empty() {
                String::from("远征路线")
            } else {
                format!(
                    "远征路线 · {} 成功 / {} 失败",
                    wins,
                    self.missions.len() - wins
                )
            };
            zones.push(zone("journey", TableSlot::Center, &label, track));
        }
        if collecting {
            let (label, asset) = if self.stage == Stage::Quest {
                ("试炼之杯", "quest-back")
            } else {
                ("圆桌票箱", "vote-back")
            };
            let mut back = card(asset, "密封票");
            back.face_down = true;
            let mut urn = zone("urn", TableSlot::Pile, label, Vec::new());
            urn.count = Some(self.ballots.len() as u32);
            if !self.ballots.is_empty() {
                urn.cards.push(back);
            }
            zones.push(urn);
            if !self.votes.is_empty() {
                let records = self.votes.iter().map(|v| self.vote_card(v)).collect();
                zones.push(zone("roll-call", TableSlot::Pile, "组队记录", records));
            }
        }
        if allowed && collecting {
            let kind = if self.stage == Stage::Quest {
                "mission"
            } else {
                "vote"
            };
            let cards = self
                .choices(&viewer.viewer_id)
                .iter()
                .map(|&(asset, label)| {
                    let mut c = card(asset, label);
                    c.instance_id = Some(hand_instance(&viewer.viewer_id, asset));
                    c.pick = Some(pick(kind, "choice", json!(asset)));
                    c
                })
                .collect();
            zones.push(zone("hand", TableSlot::Hand, "选择一张密封提交", cards));
        }
        UiDirective::TableScene {
            center_note: None,
            seats,
            zones,
        }
    }

    fn switch_card(&self, choice: Switch) -> TableCard {
        let included = self.options.contains(choice);
        let asset = format!(
            "roster-{}{}",
            choice.artwork(),
            if included { "-in" } else { "" }
        );
        let mut c = card(
            &asset,
            &format!(
                "{}{}",
                if included { "移除" } else { "加入" },
                choice.label()
            ),
        );
        c.pick = Some(pick("configure", "option", json!(choice)));
        c
    }

    fn quest_card(&self, round: u32, size: usize) -> TableCard {
        let result = self.missions.iter().find(|q| q.round == round);
        let current = round == self.round
            && matches!(
                self.stage,
                Stage::Propose | Stage::Council | Stage::TeamVote | Stage::Quest
            );
        let threshold = fails_needed(self.seats.len(), round);
        let (asset, status, mut detail) = if let Some(q) = result {
            let (suffix, status) = if q.succeeded {
                ("won", "成功")
            } else {
                ("lost", "失败")
            };
            (
                format!("route-{round}-{suffix}"),
                status,
                format!(
                    "队员：{}。{} 张成功，{} 张失败。",
                    self.seat_list(&q.team),
                    q.team.len() - q.fails,
                    q.fails
                ),
            )
        } else {
            let asset = format!(
                "route-{round}-{size}{}{}",
                if threshold > 1 { "-double" } else { "" },
                if current { "-current" } else { "" }
            );
            let status = if current { "本次" } else { "未执行" };
            (
                asset,
                status,
                format!("第 {round} 次远征需要 {size} 名队员，至少 {threshold} 张失败牌才会失败。"),
            )
        };
        for vote in self.votes.iter().filter(|v| v.round == round) {
            detail.push_str(&format!(
                " 第 {} 次组队（{}带队，{}）：{}",
                vote.attempt,
                self.seat_label(&vote.leader),
                if vote.passed { "通过" } else { "否决" },
                self.vote_detail(vote)
            ));
        }
        let mut c = card(&asset, &format!("第 {round} 次远征 · {size} 人 · {status}"));
        c.instance_id = Some(format!("quest-{round}"));
        c.detail = Some(detail);
        c
    }

    fn vote_card(&self, vote: &TeamVote) -> TableCard {
        let mut c = card(
            if vote.passed { "approve" } else { "reject" },
            &format!(
                "任务 {} · 第 {} 次组队 · {}",
                vote.round,
                vote.attempt,
                if vote.passed { "通过" } else { "否决" }
            ),
        );
        c.caption = Some(format!(
            "第 {} 次远征 · 第 {} 次组队",
            vote.round, vote.attempt
        ));
        c.detail = Some(format!(
            "队长：{}。{}",
            self.seat_label(&vote.leader),
            self.vote_detail(vote)
        ));
        c
    }

    fn vote_detail(&self, vote: &TeamVote) -> String {
        let voters = |yes| {
            let list = self
                .seats
                .iter()
                .filter(|p| vote.approvals.get(&p.actor_id) == Some(&yes))
                .map(|p| format!("{}号", p.seat_no))
                .collect::<Vec<_>>()
                .join("、");
            if list.is_empty() {
                String::from("无")
            } else {
                list
            }
        };
        format!(
            "提名：{}。赞成：{}。反对：{}。",
            self.seat_list(&vote.team),
            voters(true),
            voters(false)
        )
    }

    fn table_seat(&self, actor: &str) -> TableSeat {
        let mut badges = Vec::new();
        let leader =
            actor == self.leader_id() && !matches!(self.stage, Stage::Setup | Stage::Finished);
        if self.team.iter().any(|id| id == actor) {
            badges.push(badge("远征队", BadgeTone::Neutral));
        }
        if self.ballots.contains_key(actor) {
            badges.push(badge("已交票", BadgeTone::Neutral));
        }
        let mut shown = Vec::new();
        let mut status: String = if self.stage == Stage::Finished {
            let role = self.roles[actor];
            shown.push(card(&role.artwork(), role.label()));
            format!("{} · {}", role.side_label(), role.label())
        } else if let Some(previous) = self.votes.last() {
            if previous.approvals[actor] {
                "上次赞成".into()
            } else {
                "上次反对".into()
            }
        } else {
            String::new()
        };
        if leader {
            status = if status.is_empty() {
                "队长".into()
            } else {
                format!("队长 · {status}")
            };
        }
        let hidden = !self.roles.is_empty() && self.stage != Stage::Finished;
        TableSeat {
            actor_id: actor.into(),
            status,
            badges,
            dimmed: false,
            concealed: u32::from(hidden),
            back_asset: hidden.then(|| "role-back".into()),
            token_asset: leader.then(|| "crown".into()),
            shown,
            tokens: None,
        }
    }
}

fn badge(label: &str, tone: BadgeTone) -> TableBadge {
    TableBadge {
        label: label.into(),
        tone,
    }
}

fn card(asset: &str, alt: &str) -> TableCard {
    TableCard {
        instance_id: None,
        asset_id: asset.into(),
        alt: alt.into(),
        caption: None,
        detail: None,
        detail_placement: None,
        face_down: false,
        pick: None,
    }
}

fn pick(kind: &str, field: &str, value: Value) -> TablePick {
    TablePick {
        action_type: kind.into(),
        field: field.into(),
        value,
        requires: Vec::new(),
        target_ids: Vec::new(),
        primary: true,
        await_drop: None,
        hint: None,
        confirm: Some(true),
    }
}

fn zone(id: &str, slot: TableSlot, label: &str, cards: Vec<TableCard>) -> TableZone {
    TableZone {
        id: id.into(),
        slot,
        label: label.into(),
        when_field: None,
        count: None,
        order_field: None,
        cards,
        drops: None,
        tokens: None,
    }
}
