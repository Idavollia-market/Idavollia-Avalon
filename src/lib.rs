//! 阿瓦隆规则入口。以无 WASI 的无状态插件执行身份分配、圆桌表决、远征与刺杀结算。

#![cfg_attr(not(test), no_std)]

extern crate alloc;
#[cfg(not(test))]
extern crate std;

mod actions;
mod cards;
mod discussion;
mod presentation;
mod state;
mod table;
#[cfg(test)]
mod tests;
mod view;

use actions::public_event;
use alloc::vec;
use plugin_sdk::{AtpPlugin, PluginRng, abi::*, export_plugin};
use serde_json::json;
use state::Board;

/// 阿瓦隆的 Track B 插件入口，随机操作只从宿主获得种子流。
#[derive(Default)]
pub struct Avalon;

impl AtpPlugin for Avalon {
    fn init_game(
        &self,
        input: InitGameInput,
        rng: &mut impl PluginRng,
    ) -> Result<InitGameOutput, AbiError> {
        let mut board = Board::new(input.room_id, input.players)?;
        let mut events = vec![public_event(
            "round_table_opened",
            None,
            json!({"players":board.seats.len()}),
        )];
        board.deal(input.config, rng, &mut events)?;
        Ok(InitGameOutput {
            state: PluginState {
                phase: board.phase(),
                data: board.encode()?,
                // 本局仅有公开和指定席位事件，秘密角色由 Board 按查看者投影。
                identities: board
                    .seats
                    .iter()
                    .map(|seat| {
                        (
                            seat.actor_id.clone(),
                            PlayerIdentity {
                                role_id: None,
                                team_id: None,
                            },
                        )
                    })
                    .collect(),
            },
            events,
        })
    }

    fn project_view(&self, input: ProjectViewInput) -> Result<ProjectedView, AbiError> {
        Ok(Board::decode(input.state.data)?.project(input.viewer))
    }

    fn project_presentation(
        &self,
        input: ProjectPresentationInput,
    ) -> Result<Option<Presentation>, AbiError> {
        Ok(presentation::project(&input.viewer, &input.step_events))
    }

    fn validate_action(&self, input: ValidateActionInput) -> Result<ValidationResult, AbiError> {
        Ok(
            match Board::decode(input.state)?.parse(&input.actor_id, &input.action) {
                Ok(_) => ValidationResult::Valid,
                Err(message) => ValidationResult::Invalid {
                    code: "illegal_action".into(),
                    message: message.into(),
                    hint: Some("请按当前阶段提供的动作与可选席位提交。".into()),
                },
            },
        )
    }

    fn apply_action(
        &self,
        input: ApplyActionInput,
        _rng: &mut impl PluginRng,
    ) -> Result<ApplyActionOutput, AbiError> {
        let mut state = input.state;
        let mut board = Board::decode(state.data)?;
        let action = board
            .parse(&input.actor_id, &input.action)
            .map_err(|e| AbiError::new("illegal_action", e))?;
        let events = board.apply(&input.actor_id, action);
        let phase = board.phase();
        let reenter_phase = phase.name == state.phase.name
            && phase.round_num == state.phase.round_num
            && (phase.active_speaker_id != state.phase.active_speaker_id
                || board.stage == state::Stage::Finalize);
        state.phase = phase;
        state.data = board.encode()?;
        Ok(ApplyActionOutput {
            state,
            events,
            reenter_phase,
        })
    }

    fn check_victory(&self, input: CheckVictoryInput) -> Result<Option<VictoryResult>, AbiError> {
        Ok(Board::decode(input.state)?.outcome)
    }

    fn get_fallback_action(
        &self,
        input: FallbackActionInput,
    ) -> Result<Option<GameAction>, AbiError> {
        Ok(Board::decode(input.state.data)?.fallback(&input.actor_id))
    }
}

export_plugin!(Avalon);
