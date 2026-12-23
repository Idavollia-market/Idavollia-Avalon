/** 每个面板独立追踪宿主草稿。编辑可被替换，只有宿主忙时才锁定操作。 */
window.connectDraft = function (refresh) {
  let scope, latest, view, state = {}
  let readOnly = true
  const actions = window.AtpActions.connect({
    onState(next) {
      if (readOnly) return
      state = next
      refresh(state, next.action_type && next.ready ? '已预填，请在底部行动浮条确认' : '')
    },
    onResult(result) {
      if (!latest || result.request_id !== latest) return
      latest = undefined
      if (!result.ok && !['已取消', '草稿已替换', '当前行动已失效'].includes(result.error)) {
        refresh(state, result.error || '请检查行动浮条')
      }
    },
  })
  window.addEventListener('message', ({ source, data }) => {
    if (source !== parent || data?.type !== 'view_sync' || !data.view) return
    view = data.view
    readOnly = data.read_only !== false
    const key = JSON.stringify([view.room_id, view.viewer_id, view.phase_seq, view.phase, readOnly])
    if (scope !== key) {
      scope = key
      latest = undefined
      state = {}
      refresh(state, '')
    }
  })
  return {
    get busy() { return !!state.busy },
    get state() { return state },
    update(type, payload) {
      const offer = view?.allowed_actions.find(a => a.action_type === type)
      if (readOnly || state.busy || !offer || offer.payload_schema?.['x-channel']) return
      const id = actions.update(type, payload)
      if (id) latest = id
      return id
    },
  }
}

