/** 沙盒行动桥。面板只编辑已获准动作，房间请求由宿主创建。 */
;(function () {
  /** 在面板发送 ready 前安装监听，复用宿主下发的阶段与草稿。 */
  function connect({ onState, onResult } = {}) {
    let view, state
    let readOnly = true
    let sequence = 0
    function receive({ source, data }) {
      if (source !== parent || !data) return
      if (data.type === 'view_sync') {
        if (view?.phase_seq !== data.view.phase_seq) state = undefined
        view = data.view
        readOnly = data.read_only === true
      } else if (data.type === 'action_state' && view && data.expected_phase_seq === view.phase_seq) {
        state = data
        onState?.(data)
      } else if (data.type === 'action_result') onResult?.(data)
    }
    window.addEventListener('message', receive)
    function send(type, action, fields = {}) {
      if (!view || readOnly || state?.busy || !view.allowed_actions.some((a) => a.action_type === action)) return
      const request_id = 'edit-' + (++sequence)
      parent.postMessage({ type, request_id, action_type: action, expected_phase_seq: view.phase_seq, ...fields }, '*')
      return request_id
    }
    function current(type) {
      if (state?.draft_id) return send(type, state.action_type, { draft_id: state.draft_id })
    }
    return {
      begin: (action) => send('action_begin', action),
      update: (action, payload) => send('action_update', action, { payload }),
      cancel: () => current('action_cancel'),
      confirm: () => current('action_confirm'),
      close: () => window.removeEventListener('message', receive),
    }
  }
  window.AtpActions = { connect }
})()
