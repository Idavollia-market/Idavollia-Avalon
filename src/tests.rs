//! 阿瓦隆规则与隐私回归。经由插件 ABI 检查实际投影、事件范围、桌面锚点及整局重放。

use super::*;
use alloc::{collections::BTreeSet, format, string::String, vec::Vec};
use cards::{Options, Role, Switch, good_count, quests};
use serde_json::Value;
use state::Stage;

struct Stream(u64);
impl PluginRng for Stream {
    fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }
}

fn seats(n: usize) -> Vec<RoomPlayer> {
    (1..=n)
        .map(|i| RoomPlayer {
            id: format!("p{i}"),
            seat_no: i as u32,
            display_name: format!("骑士{i}"),
            player_type: PlayerType::LocalHuman,
        })
        .collect()
}

fn init(players: Vec<RoomPlayer>, rng: &mut Stream) -> Result<InitGameOutput, AbiError> {
    configured(players, rng, json!({}))
}

fn configured(
    players: Vec<RoomPlayer>,
    rng: &mut Stream,
    config: Value,
) -> Result<InitGameOutput, AbiError> {
    Avalon.init_game(
        InitGameInput {
            room_id: "arthur".into(),
            config,
            players,
            rng_seed: 18,
        },
        rng,
    )
}

fn action(kind: &str, payload: Value) -> GameAction {
    GameAction {
        action_type: kind.into(),
        payload,
        client_req_id: None,
        expected_phase_seq: None,
    }
}

fn viewer(id: &str, access: ViewerAccess) -> ViewerContext {
    ViewerContext {
        viewer_id: id.into(),
        access,
        role_id: None,
        team_id: None,
    }
}

#[derive(Clone)]
struct Game {
    state: PluginState,
    seed: u64,
}

impl Game {
    fn setup(n: usize, seed: u64) -> Self {
        Self::with_roles(n, seed, json!([])).0
    }

    fn with_roles(n: usize, seed: u64, roles: Value) -> (Self, Vec<NewEvent>) {
        let mut rng = Stream(seed);
        let out = configured(seats(n), &mut rng, json!({"roles":roles})).unwrap();
        (
            Game {
                state: out.state,
                seed: rng.0,
            },
            out.events,
        )
    }

    fn board(&self) -> Board {
        Board::decode(self.state.data.clone()).unwrap()
    }

    fn valid(&self, id: &str, a: &GameAction) -> bool {
        Avalon
            .validate_action(ValidateActionInput {
                state: self.state.data.clone(),
                actor_id: id.into(),
                action: a.clone(),
            })
            .unwrap()
            == ValidationResult::Valid
    }

    fn apply(&mut self, id: &str, a: GameAction) -> ApplyActionOutput {
        assert!(self.valid(id, &a), "{id} {:?} {:?}", self.state.phase, a);
        let mut rng = Stream(self.seed);
        let out = Avalon
            .apply_action(
                ApplyActionInput {
                    state: self.state.clone(),
                    actor_id: id.into(),
                    action: a,
                },
                &mut rng,
            )
            .unwrap();
        self.state = out.state.clone();
        self.seed = rng.0;
        out
    }

    fn step(&mut self, id: &str, kind: &str, payload: Value) -> ApplyActionOutput {
        self.apply(id, action(kind, payload))
    }

    fn deal(n: usize, seed: u64) -> Self {
        Self::setup(n, seed)
    }

    fn fallback(&self, id: &str) -> Option<GameAction> {
        Avalon
            .get_fallback_action(FallbackActionInput {
                state: self.state.clone(),
                actor_id: id.into(),
            })
            .unwrap()
    }

    fn view(&self, id: &str, access: ViewerAccess) -> ProjectedView {
        Avalon
            .project_view(ProjectViewInput {
                state: self.state.clone(),
                viewer: viewer(id, access),
            })
            .unwrap()
    }

    fn open_raising(&mut self, team: Vec<String>) {
        let leader = self.state.phase.active_speaker_id.clone().unwrap();
        self.step(&leader, "propose", json!({"target_ids":team}));
        while self.board().stage == Stage::Council {
            let speaker = self.state.phase.active_speaker_id.clone().unwrap();
            self.step(&speaker, "pass", json!({}));
        }
    }

    fn start_vote(&mut self, team: Vec<String>) {
        self.open_raising(team);
        let leader = self.board().leader_id().to_owned();
        for p in self.board().seats {
            self.step(&p.actor_id, "decline_floor", json!({}));
        }
        self.step(&leader, "confirm_team", json!({}));
    }

    fn vote(&mut self, approve: usize) -> ApplyActionOutput {
        let n = self.board().seats.len();
        let mut out = None;
        for i in 1..=n {
            out = Some(self.step(
                &format!("p{i}"),
                "vote",
                json!({"choice":if i<=approve {"approve"} else {"reject"}}),
            ));
        }
        out.unwrap()
    }
}

#[test]
fn cleans_and_sorts_participants_before_validation() {
    for n in [4, 11] {
        assert!(init(seats(n), &mut Stream(1)).is_err());
    }
    let mut players = seats(5);
    players.reverse();
    players.push(RoomPlayer {
        id: "gm".into(),
        seat_no: 0,
        display_name: "主持".into(),
        player_type: PlayerType::Gm,
    });
    let g = init(players, &mut Stream(1)).unwrap();
    let board = Board::decode(g.state.data).unwrap();
    assert_eq!(
        board.seats.iter().map(|p| p.seat_no).collect::<Vec<_>>(),
        [1, 2, 3, 4, 5]
    );
    assert!(board.roles.contains_key(board.leader_id()));
    for kind in 0..6 {
        let mut players = seats(5);
        match kind {
            0 => players[0].seat_no = 0,
            1 => players[0].seat_no = 2,
            2 => players[0].id = "p2".into(),
            3 => players[0].display_name = "  ".into(),
            4 => players[0].id = " ".into(),
            _ => players[0].player_type = PlayerType::Npc,
        }
        assert!(init(players, &mut Stream(1)).is_err());
    }
}

#[test]
fn six_source_boards_and_role_switches_match_the_physical_sets() {
    let reference = [
        (3, [2, 3, 2, 3, 3]),
        (4, [2, 3, 4, 3, 4]),
        (4, [2, 3, 3, 4, 4]),
        (5, [3, 4, 4, 5, 5]),
        (6, [3, 4, 4, 5, 5]),
        (6, [3, 4, 4, 5, 5]),
    ];
    for (offset, (good, sizes)) in reference.into_iter().enumerate() {
        let n = offset + 5;
        assert_eq!(good_count(n), good);
        assert_eq!(quests(n), sizes);
        for mask in 0..8 {
            let options = Options {
                pair: mask & 1 != 0,
                mordred: mask & 2 != 0,
                oberon: mask & 4 != 0,
            };
            assert_eq!(
                options.fits(n),
                ((mask as u32).count_ones() as usize) < n - good
            );
            if !options.fits(n) {
                continue;
            }
            let roles: Vec<_> = Switch::ALL
                .into_iter()
                .filter(|&v| options.contains(v))
                .collect();
            let g = Game::with_roles(n, 517, json!(roles)).0;
            let board = g.board();
            assert_eq!(board.roles.len(), n);
            assert_eq!(board.roles.values().filter(|r| !r.evil()).count(), good);
            for (role, enabled) in [
                (Role::Merlin, true),
                (Role::Assassin, true),
                (Role::Percival, options.pair),
                (Role::Morgana, options.pair),
                (Role::Mordred, options.mordred),
                (Role::Oberon, options.oberon),
            ] {
                assert_eq!(
                    board.roles.values().filter(|&&r| r == role).count(),
                    usize::from(enabled)
                );
            }
            assert_eq!(
                board
                    .roles
                    .values()
                    .map(|r| r.artwork())
                    .collect::<BTreeSet<_>>()
                    .len(),
                n
            );
            assert_eq!(g.state.identities.len(), n);
            assert!(
                g.state
                    .identities
                    .values()
                    .all(|id| id.role_id.is_none() && id.team_id.is_none())
            );
        }
    }
    for roles in [
        json!(["pair", "mordred"]),
        json!(["pair", "pair"]),
        json!(["unknown"]),
    ] {
        assert!(configured(seats(5), &mut Stream(18), json!({"roles":roles})).is_err());
    }
    let g = Game::deal(5, 18);
    assert!(!g.valid(g.board().leader_id(), &action("deal", json!({}))));
}

fn stage_components(view: &ProjectedView) -> Vec<&StageComponent> {
    fn walk<'a>(node: &'a LayoutNode, out: &mut Vec<&'a StageComponent>) {
        match node {
            LayoutNode::Item { content, props } => {
                if matches!(content, StageComponent::NamedSandboxPanel { .. }) {
                    assert_eq!(props.height, Some(LayoutSize::Auto));
                }
                out.push(content);
            }
            LayoutNode::Row { children, .. } | LayoutNode::Column { children, .. } => {
                for child in children {
                    walk(child, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    for dir in &view.ui_directives {
        if let UiDirective::Layout { root } = dir {
            walk(root, &mut out);
        }
    }
    out
}

fn find_table(view: &ProjectedView) -> (&[TableSeat], &[TableZone]) {
    stage_components(view)
        .into_iter()
        .find_map(|c| match c {
            StageComponent::TableScene { seats, zones } => Some((seats.as_slice(), zones.as_slice())),
            _ => None,
        })
        .expect("缺少圆桌组件")
}

fn one_of_consts(schema: &Value) -> Vec<&str> {
    schema["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["const"].as_str().unwrap())
        .collect()
}

#[test]
fn named_panels_follow_the_public_phase_and_keep_standard_actions_available() {
    fn check_layout(view: &ProjectedView, panels: &[&str]) {
        let ui = &view.ui_directives;
        assert!(matches!(ui.first(), Some(UiDirective::Layout { .. })));
        assert!(ui[1..].iter().all(|d| matches!(d, UiDirective::SecretDrawer { .. })));
        let leaves = stage_components(view);
        assert!(matches!(leaves.first(), Some(StageComponent::TableScene { .. })));
        let actual_panels: Vec<&str> = leaves
            .iter()
            .filter_map(|c| match c {
                StageComponent::NamedSandboxPanel { panel_id } => Some(panel_id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(actual_panels, panels);
        let serialized = serde_json::to_value(&ui[0]).unwrap();
        assert_eq!(serialized["component"], "layout");
        assert_eq!(
            serde_json::from_value::<UiDirective>(serialized).unwrap(),
            ui[0]
        );
    }

    let mut game = Game::deal(5, 13);
    let leader = game.board().leader_id().to_owned();
    let nomination = game.view(&leader, ViewerAccess::Player);
    check_layout(&nomination, &[]);
    let propose_offer = nomination
        .allowed_actions
        .iter()
        .find(|a| a.action_type == "propose")
        .unwrap();
    let propose_field = &propose_offer.payload_schema["properties"]["target_ids"];
    assert_eq!(propose_field["minItems"], 2);
    assert_eq!(propose_field["maxItems"], 2);
    assert_eq!(propose_field["uniqueItems"], true);
    assert_eq!(one_of_consts(&propose_field["items"]).len(), 5);
    assert!(
        propose_field["items"]["oneOf"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["title"].as_str().is_some_and(|t| !t.is_empty()))
    );
    let team = vec!["p1".into(), "p2".into()];
    game.start_vote(team.clone());

    let voting = game.view("p1", ViewerAccess::Player);
    check_layout(&voting, &["ballot", "chronicle"]);
    assert!(
        voting
            .allowed_actions
            .iter()
            .any(|a| a.action_type == "vote")
    );
    let (_, zones) = find_table(&voting);
    assert!(zones.iter().any(|z| z.id == "hand" && z.cards.len() == 2));
    let mut rejected = game.clone();
    rejected.vote(0);
    check_layout(&rejected.view("p1", ViewerAccess::Player), &["chronicle"]);

    let waiting = game.view("p2", ViewerAccess::Player);
    game.step("p1", "vote", json!({"choice":"reject"}));
    assert_eq!(waiting, game.view("p2", ViewerAccess::Player));
    let watcher = game.view("watch", ViewerAccess::Spectator);
    check_layout(&watcher, &["ballot", "chronicle"]);
    assert!(watcher.public_state.get("sealed_by").is_none());
    assert!(watcher.public_state.get("votes").is_none());
    assert!(watcher.allowed_actions.is_empty());
    assert_eq!(watcher.private_state, json!({}));
    for i in 2..=5 {
        game.step(&format!("p{i}"), "vote", json!({"choice":"approve"}));
    }
    let member = game.view("p1", ViewerAccess::Player);
    let other = game.view("p3", ViewerAccess::Player);
    for v in [&member, &other] {
        check_layout(v, &["ballot", "chronicle"]);
        assert_eq!(v.public_state["votes"][0]["approvals"]["p1"], false);
    }
    assert!(
        member
            .allowed_actions
            .iter()
            .any(|a| a.action_type == "mission")
    );
    assert!(other.allowed_actions.is_empty());
    for actor in &team {
        game.step(actor, "mission", json!({"choice":"success"}));
    }
    let next = game.view("watch", ViewerAccess::Spectator);
    check_layout(&next, &["chronicle"]);
    assert_eq!(next.public_state["missions"][0]["fails"], 0);
    assert!(next.public_state.get("sealed_by").is_none());
}

#[test]
fn route_art_matches_every_table_and_sealed_votes_stay_off_the_route() {
    let schema: Value = serde_json::from_str(include_str!("../ui_schema.json")).unwrap();
    let images = &schema["assets"]["images"];
    let watcher = viewer("watch", ViewerAccess::Spectator);
    for n in 5..=10 {
        let mut board = Game::deal(n, 7).board();
        for round in 1..=5 {
            board.round = round;
            for stage in [
                Stage::Propose,
                Stage::Council,
                Stage::Raising,
                Stage::Debate,
                Stage::Reply,
                Stage::Finalize,
                Stage::TeamVote,
                Stage::Quest,
            ] {
                board.stage = stage;
                let collecting = matches!(stage, Stage::TeamVote | Stage::Quest);
                let StageComponent::TableScene { zones, seats } = board.table(&watcher, false)
                else {
                    panic!("缺少圆桌");
                };
                let journey = zones.iter().find(|z| z.id == "journey").unwrap();
                assert_eq!(journey.cards.len(), if collecting { 1 } else { 5 });
                assert_eq!(zones.iter().any(|z| z.id == "urn"), collecting);
                assert!(!zones.iter().any(|z| z.id == "hand"));
                assert!(seats.iter().all(|s| s.shown.is_empty() && s.back_asset.as_deref() == Some("role-back")));
                let current_id = format!("quest-{round}");
                let current = journey
                    .cards
                    .iter()
                    .find(|c| c.instance_id.as_deref() == Some(&current_id))
                    .unwrap();
                assert!(current.asset_id.ends_with("-current"));
                assert_eq!(current.asset_id.contains("-double"), round == 4 && n >= 7);
                for c in zones.iter().flat_map(|z| &z.cards) {
                    assert!(
                        images.get(&c.asset_id).is_some(),
                        "未登记素材 {}",
                        c.asset_id
                    );
                }
            }
            board.missions.push(state::QuestResult {
                round,
                team: board
                    .seats
                    .iter()
                    .take(board.team_size())
                    .map(|p| p.actor_id.clone())
                    .collect(),
                fails: if round % 2 == 0 {
                    board.fail_threshold()
                } else {
                    0
                },
                succeeded: round % 2 == 1,
            });
            board.stage = Stage::Finished;
            let StageComponent::TableScene { zones, .. } = board.table(&watcher, false) else {
                panic!("缺少圆桌");
            };
            let result =
                &zones.iter().find(|z| z.id == "journey").unwrap().cards[round as usize - 1];
            assert!(images.get(&result.asset_id).is_some());
            assert_eq!(
                result.asset_id,
                format!(
                    "route-{round}-{}",
                    if round % 2 == 1 { "won" } else { "lost" }
                )
            );
        }
    }
}

#[test]
fn role_knowledge_is_seat_ordered_and_access_is_independent_of_viewer_id() {
    let (g, events) = Game::with_roles(10, 29, json!(Switch::ALL));
    let b = g.board();
    for seat in &b.seats {
        let id = seat.actor_id.as_str();
        let role = b.roles[id];
        let expected: Vec<_> = b
            .seats
            .iter()
            .filter(|p| {
                let other = b.roles[&p.actor_id];
                p.actor_id != id
                    && match role {
                        Role::Merlin => matches!(
                            other,
                            Role::Assassin | Role::Morgana | Role::Oberon | Role::Minion(_)
                        ),
                        Role::Percival => matches!(other, Role::Merlin | Role::Morgana),
                        Role::Assassin | Role::Mordred | Role::Morgana | Role::Minion(_) => {
                            matches!(
                                other,
                                Role::Assassin | Role::Mordred | Role::Morgana | Role::Minion(_)
                            )
                        }
                        _ => false,
                    }
            })
            .map(|p| &p.actor_id)
            .collect();
        let view = g.view(id, ViewerAccess::Player);
        assert_eq!(
            view.private_state
                .get("sightings")
                .cloned()
                .unwrap_or(json!([])),
            json!(expected)
        );
        assert_eq!(view.private_state["role_id"], format!("held:{}", role.id()));
        assert!(view.ui_directives.iter().any(|d| matches!(
            d,
            UiDirective::SecretDrawer {
                press_to_reveal: true,
                ..
            }
        )));
        assert!(events.iter().any(|e| e.event_type == "role_dealt"
            && e.actor_id.as_deref() == Some(id)
            && e.visibility
                == VisibilityScope::Players {
                    targets: vec![id.into()]
                }
            && e.payload["sightings"] == json!(expected)));
        let spec = g.view(id, ViewerAccess::Spectator);
        assert_eq!(spec.private_state, json!({}));
        assert_eq!(spec.public_state, view.public_state);
        assert!(spec.allowed_actions.is_empty());
        assert!(
            !spec
                .ui_directives
                .iter()
                .any(|d| matches!(d, UiDirective::SecretDrawer { .. }))
        );
        assert!(spec.public_state.get("revealed_roles").is_none());
    }
    for access in [
        ViewerAccess::GameMaster,
        ViewerAccess::AuthorizedSpectator,
        ViewerAccess::AuthorizedReplay,
    ] {
        let v = g.view("p1", access);
        assert_eq!(v.private_state["roles"].as_object().unwrap().len(), 10);
        assert!(v.allowed_actions.is_empty());
    }
    let unknown = g.view("outsider", ViewerAccess::Player);
    assert_eq!(unknown.private_state, json!({}));
    assert!(unknown.allowed_actions.is_empty());
}

#[test]
fn proposal_checks_cardinality_uniqueness_and_turn_and_council_rotates() {
    let mut g = Game::deal(6, 15);
    let leader = g.state.phase.active_speaker_id.clone().unwrap();
    let b = g.board();
    let other = b
        .seats
        .iter()
        .find(|p| p.actor_id != leader)
        .unwrap()
        .actor_id
        .clone();
    for payload in [
        json!({"target_ids":["p1"]}),
        json!({"target_ids":["p1","p1"]}),
        json!({"target_ids":["p1","outsider"]}),
        json!({"target_ids":["p1",1]}),
        json!({"target_ids":["p1","p2"],"role":"merlin"}),
    ] {
        assert!(!g.valid(&leader, &action("propose", payload)));
    }
    assert!(!g.valid(
        &other,
        &action("propose", json!({"target_ids":["p1","p2"]}))
    ));
    let team = vec!["p2", "p1"];
    let proposal = g.view(&leader, ViewerAccess::Player);
    let propose_field = &proposal.allowed_actions[0].payload_schema["properties"]["target_ids"];
    assert_eq!(propose_field["minItems"], 2);
    assert_eq!(propose_field["maxItems"], 2);
    assert_eq!(one_of_consts(&propose_field["items"]).len(), 6);
    g.step(&leader, "propose", json!({"target_ids":team}));
    assert_eq!(g.board().team, ["p1", "p2"]);
    for i in 0..6 {
        let speaker = b.seats[(b.leader + i) % 6].actor_id.clone();
        assert_eq!(g.state.phase.active_speaker_id, Some(speaker.clone()));
        let speak_offer = g
            .view(&speaker, ViewerAccess::Player)
            .allowed_actions
            .into_iter()
            .find(|a| a.action_type == "speak")
            .unwrap();
        assert_eq!(speak_offer.payload_schema["x-channel"], "turn");
        assert!(!g.valid(&speaker, &action("speak", json!({"content":"  "}))));
        let out = g.step(
            &speaker,
            "speak",
            json!({"content":format!("第{}席发言",i+1)}),
        );
        assert_eq!(out.reenter_phase, i < 5);
        assert!(
            out.events
                .iter()
                .any(|e| e.event_type == "player_spoke" && e.visibility == VisibilityScope::Public)
        );
        assert!(
            g.view(&speaker, ViewerAccess::Player)
                .public_state
                .get("speeches")
                .is_none()
        );
    }
    assert_eq!(g.board().stage, Stage::Raising);
    assert!(g.state.phase.active_speaker_id.is_none());
}

/// 以队长为起点的座次，测试不依赖发牌种子产生的具体队长。
fn order(g: &Game) -> Vec<String> {
    let b = g.board();
    b.seats
        .iter()
        .cycle()
        .skip(b.leader)
        .take(b.seats.len())
        .map(|s| s.actor_id.clone())
        .collect()
}

#[test]
fn sealed_hands_keep_other_views_stable_and_never_depend_on_arrival_order() {
    let mut g = Game::deal(6, 15);
    let p = order(&g);
    g.open_raising(p[..2].to_vec());
    assert_eq!(g.state.phase.floor_mode, FloorMode::Concurrent);
    let mut reverse = g.clone();
    let before = g.view(&p[0], ViewerAccess::Player);
    let public = g.view("watch", ViewerAccess::Spectator);
    let choices = [
        "request_floor",
        "decline_floor",
        "finish_discussion",
        "request_floor",
        "request_floor",
        "decline_floor",
    ];
    for i in (1..6).rev() {
        let out = g.step(&p[i], choices[i], json!({}));
        assert!(visible(&out.events, &p[0]).is_empty());
        assert_eq!(g.view(&p[0], ViewerAccess::Player), before);
        assert_eq!(g.view("watch", ViewerAccess::Spectator), public);
        assert!(!g.valid(&p[i], &action("request_floor", json!({}))));
        assert!(
            g.view(&p[i], ViewerAccess::Player)
                .allowed_actions
                .is_empty()
        );
        assert!(g.fallback(&p[i]).is_none());
    }
    assert_eq!(
        g.view(&p[4], ViewerAccess::Player).private_state["own_hand"],
        "request"
    );
    g.step(&p[0], choices[0], json!({}));
    for i in 0..6 {
        reverse.step(&p[i], choices[i], json!({}));
    }
    assert_eq!(g.state, reverse.state);
    assert_eq!(
        g.view("watch", ViewerAccess::Spectator).public_state["discussion"]["queue"],
        json!([p[0], p[3], p[4]])
    );
    g.step(
        &p[0],
        "challenge",
        json!({"target_id":p[3],"content":"为什么不认可这支队伍？"}),
    );
    assert_eq!(g.state.phase.active_speaker_id.as_ref(), Some(&p[3]));
    g.step(
        &p[3],
        "speak",
        json!({"content":"上一次他们的票型不一致。"}),
    );
    // 刚答完的玩家移到队尾，仍能参与本轮。
    assert!(
        g.step(&p[4], "speak", json!({"content":"建议保留原队。"}))
            .reenter_phase
    );
    g.step(&p[3], "pass", json!({}));
    assert_eq!(g.board().discussion.round, 2);
    assert!(!g.valid(&p[2], &action("request_floor", json!({}))));
    for i in [0, 1, 3, 4, 5] {
        g.step(
            &p[i],
            if i == 1 {
                "request_floor"
            } else {
                "decline_floor"
            },
            json!({}),
        );
    }
    g.step(
        &p[1],
        "challenge",
        json!({"target_id":p[2],"content":"同意吗？"}),
    );
    g.step(&p[2], "pass", json!({}));
    assert_eq!(g.board().stage, Stage::Finalize);
    assert_eq!(g.board().discussion.used, 4);
}

#[test]
fn questions_interrupt_the_council_without_losing_turns_or_nesting() {
    let mut g = Game::deal(5, 43);
    let p = order(&g);
    g.step(&p[0], "propose", json!({"target_ids":p[..2]}));
    let offer = g
        .view(&p[0], ViewerAccess::Player)
        .allowed_actions
        .into_iter()
        .find(|a| a.action_type == "challenge")
        .unwrap();
    assert_eq!(
        offer.payload_schema["properties"]["content"]["maxLength"],
        300
    );
    assert!(offer.payload_schema.get("x-channel").is_none());
    for payload in [
        json!({"target_id":p[0],"content":"自己"}),
        json!({"target_id":"watch","content":"观众"}),
        json!({"target_id":p[4],"content":" "}),
        json!({"target_id":p[4],"content":"人".repeat(301)}),
        json!({"target_id":p[4],"content":"合法","extra":true}),
    ] {
        assert!(!g.valid(&p[0], &action("challenge", payload)));
    }
    for i in 0..2 {
        let out = g.step(
            &p[i],
            "challenge",
            json!({"target_id":p[4],"content":"问".repeat(300)}),
        );
        let events = visible(&out.events, "watch");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].payload["target_id"], p[4]);
        assert_eq!(g.board().stage, Stage::Reply);
        assert!(!g.valid(&p[i + 1], &action("pass", json!({}))));
        assert!(!g.valid(
            &p[4],
            &action("challenge", json!({"target_id":p[2],"content":"追问"}))
        ));
        assert!(!g.valid(&p[4], &action("speak", json!({"content":"答".repeat(201)}))));
        assert_eq!(g.fallback(&p[4]).unwrap().action_type, "pass");
        g.step(&p[4], "speak", json!({"content":"答".repeat(200)}));
        assert_eq!(g.state.phase.active_speaker_id.as_ref(), Some(&p[i + 1]));
    }
    assert!(!g.valid(
        &p[2],
        &action("challenge", json!({"target_id":p[4],"content":"第三次"}))
    ));
    for id in &p[2..] {
        g.step(id, "pass", json!({}));
    }
    assert_eq!(g.board().remaining(), 6);
    for id in &p {
        g.step(id, "request_floor", json!({}));
    }
    g.step(
        &p[0],
        "challenge",
        json!({"target_id":p[3],"content":"你怎么看？"}),
    );
    g.step(&p[3], "pass", json!({}));
    for id in &p[1..] {
        g.step(id, "pass", json!({}));
    }
    for id in &p {
        g.step(id, "request_floor", json!({}));
    }
    for id in &p[1..] {
        g.step(id, "speak", json!({"content":"赞成。"}));
    }
    assert_eq!(g.board().remaining(), 1);
    assert!(!g.valid(
        &p[0],
        &action("challenge", json!({"target_id":p[3],"content":"再问"}))
    ));
    g.step(&p[0], "speak", json!({"content":"最后一次"}));
    assert_eq!(g.board().remaining(), 0);
    assert_eq!(g.board().stage, Stage::Finalize);
}

#[test]
fn cap_reserves_a_reply_and_discards_pending_speakers() {
    let mut g = Game::deal(5, 68);
    let p = order(&g);
    g.open_raising(p[..2].to_vec());
    for id in &p {
        g.step(id, "request_floor", json!({}));
    }
    for id in &p {
        g.step(id, "speak", json!({"content":"第一轮"}));
    }
    for id in &p {
        g.step(id, "request_floor", json!({}));
    }
    g.step(&p[0], "speak", json!({"content":"再补充"}));
    g.step(
        &p[1],
        "challenge",
        json!({"target_id":p[4],"content":"你同意吗？"}),
    );
    g.step(&p[4], "speak", json!({"content":"同意。"}));
    assert_eq!(g.board().stage, Stage::Finalize);
    assert!(g.board().discussion.queue.is_empty());
    assert_eq!(g.board().remaining(), 0);
}

#[test]
fn leader_summarizes_once_and_only_the_final_roster_is_voted_on() {
    let mut g = Game::deal(6, 3);
    let p = order(&g);
    g.open_raising(p[..2].to_vec());
    for id in &p {
        g.step(id, "finish_discussion", json!({}));
    }
    assert_eq!(g.board().stage, Stage::Finalize);
    assert_eq!(g.fallback(&p[0]).unwrap().action_type, "confirm_team");
    assert!(!g.valid(&p[1], &action("confirm_team", json!({}))));
    assert!(
        g.step(&p[0], "speak", json!({"content":"改带另外两人。"}))
            .reenter_phase
    );
    assert!(!g.valid(&p[0], &action("speak", json!({"content":"重复"}))));
    assert!(!g.valid(
        &p[0],
        &action("revise_team", json!({"target_ids":[p[2],p[2]]}))
    ));
    assert!(!g.valid(&p[0], &action("revise_team", json!({"target_ids":[p[2]]}))));
    g.step(&p[0], "revise_team", json!({"target_ids":p[2..4]}));
    assert_eq!(g.board().stage, Stage::TeamVote);
    assert!(!g.valid(&p[0], &action("confirm_team", json!({}))));
    let mut reject = g.clone();
    reject.vote(0);
    reject.open_raising(p[..2].to_vec());
    assert_eq!(reject.board().remaining(), 9);
    assert!(
        p.iter()
            .all(|id| reject.valid(id, &action("request_floor", json!({}))))
    );
    g.vote(6);
    let b = g.board();
    assert_eq!(b.team, b.votes[0].team);
    for (i, id) in p.iter().enumerate() {
        assert_eq!(b.may_act(id), (2..4).contains(&i));
    }
}

#[test]
fn strict_majority_and_five_consecutive_rejections() {
    let mut g = Game::deal(6, 3);
    for rejection in 1..=5 {
        let b = g.board();
        let leader = b.leader;
        g.start_vote(vec!["p1".into(), "p2".into()]);
        let out = g.vote(3);
        let b = g.board();
        assert_eq!(b.votes.len(), rejection);
        assert!(!b.votes.last().unwrap().passed);
        let reveal = out
            .events
            .iter()
            .find(|e| e.event_type == "team_revealed")
            .unwrap();
        assert_eq!(reveal.payload["approvals"].as_object().unwrap().len(), 6);
        assert_eq!(b.rejects, rejection);
        assert!(b.ballots.is_empty());
        if rejection < 5 {
            assert_eq!(b.stage, Stage::Propose);
            assert_eq!(b.leader, (leader + 1) % 6);
            assert_eq!(b.round, 1);
        }
    }
    let b = g.board();
    assert_eq!(b.outcome.unwrap().reason, "five_rejections");
    let mut g = Game::deal(6, 3);
    for _ in 0..4 {
        g.start_vote(vec!["p1".into(), "p2".into()]);
        g.vote(2);
    }
    g.start_vote(vec!["p1".into(), "p2".into()]);
    g.vote(4);
    assert_eq!(g.board().stage, Stage::Quest);
    assert_eq!(g.board().rejects, 0);
}

fn visible(events: &[NewEvent], id: &str) -> Vec<GameEvent> {
    events.iter().enumerate().filter(|(_,e)|e.visibility==VisibilityScope::Public || matches!(&e.visibility,VisibilityScope::Players{targets} if targets.iter().any(|s|s==id)))
        .map(|(i,e)|GameEvent { seq:i as u64+1,event_type:e.event_type.clone(),actor_id:e.actor_id.clone(),payload:e.payload.clone(),visibility:e.visibility.clone(),created_at_ms:0 }).collect()
}

#[test]
fn two_hidden_ballots_are_indistinguishable_until_their_proper_reveal() {
    let mut a = Game::deal(5, 19);
    let board = a.board();
    let evil: Vec<_> = board
        .seats
        .iter()
        .filter(|p| board.roles[&p.actor_id].evil())
        .map(|p| p.actor_id.clone())
        .collect();
    let outsider = board
        .seats
        .iter()
        .find(|p| !evil.contains(&p.actor_id))
        .unwrap()
        .actor_id
        .clone();
    a.start_vote(evil.clone());
    let mut b = a.clone();
    a.step(&evil[0], "vote", json!({"choice":"approve"}));
    b.step(&evil[0], "vote", json!({"choice":"reject"}));
    assert_eq!(
        a.view(&outsider, ViewerAccess::Player),
        b.view(&outsider, ViewerAccess::Player)
    );
    assert_eq!(
        a.view("watch", ViewerAccess::Spectator),
        b.view("watch", ViewerAccess::Spectator)
    );
    assert!(!a.valid(&evil[0], &action("vote", json!({"choice":"reject"}))));
    for p in board.seats.iter().filter(|p| p.actor_id != evil[0]) {
        a.step(&p.actor_id, "vote", json!({"choice":"approve"}));
    }
    assert_eq!(a.board().stage, Stage::Quest);
    assert!(!a.valid(&outsider, &action("mission", json!({"choice":"success"}))));
    let mut b = a.clone();
    let before = a.view(&evil[0], ViewerAccess::Player);
    let a1 = a.step(&evil[0], "mission", json!({"choice":"fail"}));
    let b1 = b.step(&evil[0], "mission", json!({"choice":"success"}));
    assert!(!a.valid(&evil[0], &action("mission", json!({"choice":"success"}))));
    assert_eq!(
        a.view(&outsider, ViewerAccess::Player),
        b.view(&outsider, ViewerAccess::Player)
    );
    assert_eq!(
        a.view("watch", ViewerAccess::Spectator),
        b.view("watch", ViewerAccess::Spectator)
    );
    assert_eq!(
        a.view(&evil[0], ViewerAccess::Player).private_state["own_ballot"],
        false
    );
    for (id, access) in [
        (&*outsider, ViewerAccess::Player),
        ("watch", ViewerAccess::Spectator),
    ] {
        let events = visible(&a1.events, id);
        assert_eq!(events, visible(&b1.events, id));
        assert!(events.is_empty());
        assert!(presentation::project(&viewer(id, access), &events).is_none());
        assert_eq!(a.view(id, access), b.view(id, access));
    }
    let hand_id = actions::hand_instance(&evil[0], "fail");
    let (_, before_zones) = find_table(&before);
    assert!(before_zones.iter().flat_map(|z| &z.cards).any(|c| c.instance_id.as_ref() == Some(&hand_id) && c.pick.as_ref().is_some_and(|p| p.value == "fail")));
    let own = presentation::project(
        &viewer(&evil[0], ViewerAccess::Player),
        &visible(&a1.events, &evil[0]),
    )
    .unwrap();
    assert_eq!(own.cues[0].from, Some(BoardAnchor::instance(hand_id)));
    assert_eq!(own.cues[0].face, Some(CardFace::Down));
    let a2 = a.step(&evil[1], "mission", json!({"choice":"success"}));
    let b2 = b.step(&evil[1], "mission", json!({"choice":"fail"}));
    assert_eq!(visible(&a2.events, "watch"), visible(&b2.events, "watch"));
    assert_eq!(a.state, b.state);
    let result = a.board();
    assert_eq!(result.missions[0].fails, 1);
    assert!(!result.missions[0].succeeded);
    assert!(result.ballots.is_empty());
    let last = presentation::project(
        &viewer("watch", ViewerAccess::Spectator),
        &visible(&a2.events, "watch"),
    )
    .unwrap();
    assert_eq!(last.cues[0].to, Some(BoardAnchor::instance("quest-1")));
    assert_eq!(last.cues[0].group, 0);
}

#[test]
fn mission_threshold_and_alignment_restrictions_match_each_board() {
    for n in 5..=10 {
        for round in 1..=5 {
            for fails in 0..=2 {
                let mut g = Game::deal(n, 7);
                let mut b = g.board();
                b.round = round;
                b.stage = Stage::Quest;
                b.missions = (1..round)
                    .map(|r| state::QuestResult {
                        round: r,
                        team: b.seats[..quests(n)[r as usize - 1]]
                            .iter()
                            .map(|p| p.actor_id.clone())
                            .collect(),
                        fails: if r % 2 == 1 {
                            0
                        } else if n >= 7 && r == 4 {
                            2
                        } else {
                            1
                        },
                        succeeded: r % 2 == 1,
                    })
                    .collect();
                let mut ids = b.seats.clone();
                ids.sort_by_key(|p| !b.roles[&p.actor_id].evil());
                b.team = ids
                    .iter()
                    .take(b.team_size())
                    .map(|p| p.actor_id.clone())
                    .collect();
                g.state.phase = b.phase();
                g.state.data = b.encode().unwrap();
                for (i, id) in b.team.iter().enumerate() {
                    if !b.roles[id].evil() {
                        assert!(!g.valid(id, &action("mission", json!({"choice":"fail"}))));
                        assert_eq!(
                            one_of_consts(
                                &g.view(id, ViewerAccess::Player).allowed_actions[0].payload_schema
                                    ["properties"]["choice"]
                            ),
                            vec!["success"]
                        );
                    }
                    g.step(
                        id,
                        "mission",
                        json!({"choice":if i<fails {"fail"}else{"success"}}),
                    );
                }
                let done = g.board();
                assert_eq!(
                    done.missions.last().unwrap().succeeded,
                    fails == 0 || (round == 4 && n >= 7 && fails == 1)
                );
            }
        }
    }
}

#[test]
fn assassination_uses_only_known_allies_and_resolves_both_winners() {
    let mut g = Game::with_roles(7, 32, json!(["oberon"])).0;
    for _ in 0..3 {
        let b = g.board();
        let team: Vec<_> = b.seats[..b.team_size()]
            .iter()
            .map(|p| p.actor_id.clone())
            .collect();
        g.start_vote(team.clone());
        g.vote(7);
        for id in team {
            g.step(&id, "mission", json!({"choice":"success"}));
        }
    }
    let b = g.board();
    assert_eq!(b.stage, Stage::Assassination);
    assert!(b.outcome.is_none());
    let seat_of = |role| b.roles.iter().find(|(_, r)| **r == role).unwrap().0.clone();
    let assassin = seat_of(Role::Assassin);
    let merlin = seat_of(Role::Merlin);
    let oberon = seat_of(Role::Oberon);
    let suspects = b.suspects(&assassin);
    assert!(suspects.contains(&merlin));
    assert!(suspects.contains(&oberon));
    assert!(!suspects.contains(&assassin));
    assert!(
        g.view("watch", ViewerAccess::Spectator)
            .active_speaker_id
            .is_none()
    );
    let assassin_view = g.view(&assassin, ViewerAccess::Player);
    let assassinate_offer = assassin_view
        .allowed_actions
        .iter()
        .find(|a| a.action_type == "assassinate")
        .unwrap();
    let suspect_consts = one_of_consts(&assassinate_offer.payload_schema["properties"]["target_id"]);
    assert_eq!(suspect_consts, suspects.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(!g.valid(
        &merlin,
        &action("assassinate", json!({"target_id":assassin}))
    ));
    g.step(
        &oberon,
        "speak",
        json!({"content":"请再看看第一轮的提名。"}),
    );
    assert!(
        g.view(&oberon, ViewerAccess::Player)
            .allowed_actions
            .is_empty()
    );
    for (target, side, reason) in [
        (merlin, "evil", "merlin_found"),
        (oberon, "good", "merlin_safe"),
    ] {
        let mut end = g.clone();
        end.step(&assassin, "assassinate", json!({"target_id":target}));
        let victory = Avalon
            .check_victory(CheckVictoryInput {
                state: end.state.data.clone(),
            })
            .unwrap()
            .unwrap();
        assert_eq!(victory.reason, reason);
        assert_eq!(victory.winning_teams, [side]);
        assert!(
            victory
                .winner_ids
                .iter()
                .all(|id| b.roles[id].side() == side)
        );
        let view = end.view("watch", ViewerAccess::Spectator);
        assert_eq!(
            view.public_state["revealed_roles"]
                .as_object()
                .unwrap()
                .len(),
            7
        );
        assert!(view.allowed_actions.is_empty());
        assert_eq!(view.private_state, json!({}));
    }
}

#[test]
fn three_failed_quests_finish_without_assassination() {
    let mut g = Game::deal(5, 4);
    for _ in 0..3 {
        let b = g.board();
        let mut seats = b.seats.clone();
        seats.sort_by_key(|p| !b.roles[&p.actor_id].evil());
        let team: Vec<_> = seats[..b.team_size()]
            .iter()
            .map(|p| p.actor_id.clone())
            .collect();
        g.start_vote(team.clone());
        g.vote(5);
        for (i, id) in team.iter().enumerate() {
            g.step(
                id,
                "mission",
                json!({"choice":if i==0 {"fail"}else{"success"}}),
            );
        }
    }
    let b = g.board();
    assert_eq!(b.stage, Stage::Finished);
    assert_eq!(b.outcome.unwrap().reason, "three_failed_quests");
}

#[test]
fn fallback_games_replay_identically_for_all_six_player_counts() {
    for n in 5..=10 {
        let mut a = Game::setup(n, 127);
        let mut b = a.clone();
        let mut steps = 0;
        while a.board().stage != Stage::Finished {
            let (id, act) = a
                .board()
                .seats
                .iter()
                .find_map(|p| a.fallback(&p.actor_id).map(|x| (p.actor_id.clone(), x)))
                .expect("未到终局必有推进动作");
            assert_eq!(b.fallback(&id), Some(act.clone()));
            let first = a.apply(&id, act.clone());
            let repeat = b.apply(&id, act);
            assert_eq!(first.events, repeat.events);
            assert_eq!(first.state, repeat.state);
            assert_eq!(a.seed, b.seed);
            steps += 1;
            assert!(steps <= 3 * (3 * n + 2 + 5) + 1);
        }
        for seat in a.board().seats {
            assert!(a.fallback(&seat.actor_id).is_none());
        }
    }
}
