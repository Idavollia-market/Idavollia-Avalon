//! 圆桌增量演出。只从宿主裁剪后的本步事件取数据，任何视角的入箱票都保持背面朝上。

use alloc::{format, string::ToString};
use plugin_sdk::{CueBuilder, PresentationBuilder, abi::*};

pub(super) fn project(viewer: &ViewerContext, events: &[GameEvent]) -> Option<Presentation> {
    let mut batch = PresentationBuilder::new(events.last()?.seq.to_string());
    for e in events {
        match e.event_type.as_str() {
            "team_proposed" | "team_revised" => {
                for id in e.payload["team"]
                    .as_array()?
                    .iter()
                    .filter_map(|v| v.as_str())
                {
                    batch.push(
                        CueBuilder::new(MotionKind::Badge)
                            .to(BoardAnchor::seat(id))
                            .result("远征队"),
                    );
                }
            }
            "ballot_sealed" => {
                let actor = e.actor_id.as_deref()?;
                let own = viewer.access == ViewerAccess::Player && viewer.viewer_id == actor;
                let anchor = events
                    .iter()
                    .find(|r| own && r.event_type == "ballot_receipt" && r.actor_id == e.actor_id)
                    .and_then(|r| r.payload["instance"].as_str())
                    .map(BoardAnchor::instance)
                    .unwrap_or_else(|| BoardAnchor::seat(actor));
                let back = if e.payload["urn"] == "quest" {
                    "quest-back"
                } else {
                    "vote-back"
                };
                batch.push(
                    CueBuilder::new(MotionKind::Move)
                        .from(anchor)
                        .to(BoardAnchor::pile("urn"))
                        .subject(MotionSubject::asset(back, None))
                        .face(CardFace::Down),
                );
            }
            "team_revealed" => {
                batch.next_group();
                for (id, yes) in e.payload["approvals"].as_object()? {
                    let (asset, label) = if yes.as_bool()? {
                        ("approve", "赞成")
                    } else {
                        ("reject", "反对")
                    };
                    batch.push(
                        CueBuilder::new(MotionKind::Flip)
                            .from(BoardAnchor::pile("urn"))
                            .to(BoardAnchor::seat(id))
                            .subject(MotionSubject::asset(asset, Some(label.into())))
                            .face(CardFace::Up),
                    );
                }
            }
            "quest_resolved" => {
                let round = e.payload["round"].as_u64()?;
                let success = e.payload["succeeded"].as_bool()?;
                let asset = if success { "seal-good" } else { "seal-evil" };
                let fails = e.payload["fails"].as_u64()?;
                batch.next_group().push(
                    CueBuilder::new(MotionKind::Flip)
                        .from(BoardAnchor::pile("urn"))
                        .to(BoardAnchor::instance(format!("quest-{round}")))
                        .subject(MotionSubject::asset(asset, None))
                        .face(CardFace::Up)
                        .result(format!("{fails} 张失败牌")),
                );
            }
            "assassin_named" => {
                batch.push(
                    CueBuilder::new(MotionKind::Highlight)
                        .to(BoardAnchor::seat(e.payload["target_id"].as_str()?))
                        .title("刺客指认"),
                );
            }
            _ => {}
        }
    }
    batch.build()
}
