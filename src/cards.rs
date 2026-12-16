//! 阿瓦隆身份牌与人数板。依据中文模组的身份牌堆、三组可选角色及六块任务板配牌。

use alloc::{format, string::String, vec, vec::Vec};
use serde::{Deserialize, Serialize};

/// 与原模组的三枚开局开关对应，派西维尔和莫甘娜成对加入。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Options {
    pub pair: bool,
    pub mordred: bool,
    pub oberon: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Switch {
    Pair,
    Mordred,
    Oberon,
}

impl Switch {
    pub const ALL: [Self; 3] = [Self::Pair, Self::Mordred, Self::Oberon];

    pub fn label(self) -> &'static str {
        match self {
            Self::Pair => "派西维尔与莫甘娜",
            Self::Mordred => "莫德雷德",
            Self::Oberon => "奥伯伦",
        }
    }

    pub fn artwork(self) -> &'static str {
        match self {
            Self::Pair => "pair",
            Self::Mordred => "mordred",
            Self::Oberon => "oberon",
        }
    }
}

impl Options {
    pub fn contains(self, choice: Switch) -> bool {
        match choice {
            Switch::Pair => self.pair,
            Switch::Mordred => self.mordred,
            Switch::Oberon => self.oberon,
        }
    }

    pub fn toggled(mut self, choice: Switch) -> Self {
        let value = match choice {
            Switch::Pair => &mut self.pair,
            Switch::Mordred => &mut self.mordred,
            Switch::Oberon => &mut self.oberon,
        };
        *value = !*value;
        self
    }

    pub fn fits(self, players: usize) -> bool {
        1 + usize::from(self.pair) + usize::from(self.mordred) + usize::from(self.oberon)
            <= players - good_count(players)
    }

    /// 忠臣和爪牙各有独立牌面，同一类身份共用能力。
    pub fn deck(self, players: usize) -> Vec<Role> {
        let mut roles = vec![Role::Merlin, Role::Assassin];
        if self.pair {
            roles.extend([Role::Percival, Role::Morgana]);
        }
        if self.mordred {
            roles.push(Role::Mordred);
        }
        if self.oberon {
            roles.push(Role::Oberon);
        }
        let servants = good_count(players) - 1 - usize::from(self.pair);
        roles.extend((1..=servants as u8).map(Role::Servant));
        let minions = players - roles.len();
        roles.extend((1..=minions as u8).map(Role::Minion));
        roles
    }
}

pub(super) fn good_count(players: usize) -> usize {
    [3, 4, 4, 5, 6, 6][players - 5]
}

pub(super) fn quests(players: usize) -> [usize; 5] {
    match players {
        5 => [2, 3, 2, 3, 3],
        6 => [2, 3, 4, 3, 4],
        7 => [2, 3, 3, 4, 4],
        _ => [3, 4, 4, 5, 5],
    }
}

/// 第四次远征在七人及以上的牌桌上需要两张失败牌。
pub(super) fn fails_needed(players: usize, round: u32) -> usize {
    if players >= 7 && round == 4 { 2 } else { 1 }
}

/// 数字只用于对应忠臣与爪牙的不同原画。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Role {
    Merlin,
    Percival,
    Servant(u8),
    Assassin,
    Morgana,
    Mordred,
    Oberon,
    Minion(u8),
}

impl Role {
    pub fn id(self) -> &'static str {
        match self {
            Self::Merlin => "merlin",
            Self::Percival => "percival",
            Self::Servant(_) => "servant",
            Self::Assassin => "assassin",
            Self::Morgana => "morgana",
            Self::Mordred => "mordred",
            Self::Oberon => "oberon",
            Self::Minion(_) => "minion",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Merlin => "梅林",
            Self::Percival => "派西维尔",
            Self::Servant(_) => "亚瑟王的忠臣",
            Self::Assassin => "刺客",
            Self::Morgana => "莫甘娜",
            Self::Mordred => "莫德雷德",
            Self::Oberon => "奥伯伦",
            Self::Minion(_) => "莫德雷德的爪牙",
        }
    }

    pub fn artwork(self) -> String {
        match self {
            Self::Servant(n) => format!("servant-{n}"),
            Self::Minion(n) => format!("minion-{n}"),
            other => other.id().into(),
        }
    }

    pub fn evil(self) -> bool {
        !matches!(self, Self::Merlin | Self::Percival | Self::Servant(_))
    }
    pub fn side(self) -> &'static str {
        if self.evil() { "evil" } else { "good" }
    }
    pub fn side_label(self) -> &'static str {
        if self.evil() { "邪恶" } else { "正义" }
    }

    /// 认人只返回席位集合。派西维尔看到的两名候选在同一个集合内，顺序与身份无关。
    pub fn sees(self, other: Self) -> bool {
        match self {
            Self::Merlin => other.evil() && other != Self::Mordred,
            Self::Percival => matches!(other, Self::Merlin | Self::Morgana),
            Self::Servant(_) | Self::Oberon => false,
            _ => other.evil() && other != Self::Oberon,
        }
    }

    pub fn sight_label(self) -> &'static str {
        match self {
            Self::Merlin => "你认出的邪恶席位（莫德雷德不可见）",
            Self::Percival => "梅林与莫甘娜（无法分辨）",
            Self::Servant(_) | Self::Oberon => "你没有额外的认人信息",
            _ => "你认出的邪恶同伴（奥伯伦不可见）",
        }
    }
}
