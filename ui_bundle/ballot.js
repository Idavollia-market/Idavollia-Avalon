/** 收票处。仅展示本人回执，依据本席已获准的牌桌点选项提交密封票。 */
const ballot = document.getElementById('ballot')
const fields = ballot.querySelector('fieldset')
const choices = document.getElementById('choices')
const seal = document.getElementById('seal')
const receipts = document.getElementById('receipts')
const feedback = document.getElementById('feedback')
let offer
let phaseSeq
let grantKey
let pending
let serial = 0

function syncControls() {
  fields.disabled = Boolean(pending)
  seal.disabled = !offer || Boolean(pending) || !choices.querySelector('input:checked')
}

function showBallot(view, readOnly) {
  const mission = view.phase === 'quest'
  const kind = mission ? 'mission' : 'vote'
  const { team = [] } = view.public_state
  const voters = mission ? view.players.filter(p => team.includes(p.actor_id)) : view.players
  document.getElementById('title').textContent = mission ? '圣杯试炼' : '组队表决'
  document.getElementById('count').textContent = '共 ' + voters.length + ' 席，收齐后揭晓'
  receipts.replaceChildren(...voters.map(player => {
    const item = document.createElement('li')
    const done = player.actor_id === view.viewer_id && typeof view.private_state?.own_ballot === 'boolean'
    item.dataset.sealed = String(done)
    item.textContent = seatList([player]) + (done ? ' · 已交' : '')
    return item
  }))

  phaseSeq = view.phase_seq
  offer = readOnly ? undefined : view.allowed_actions.find(action => action.action_type === kind)
  const leaves = view.ui_directives.flatMap(item => item.component === 'row' ? item.children : [item])
  const table = leaves.find(item => item.component === 'table_scene')
  const hand = table?.zones.find(zone => zone.slot === 'hand')
  const allowed = offer?.payload_schema.properties?.choice?.enum ?? []
  const cards = (hand?.cards ?? []).filter(card =>
    card.pick?.action_type === kind && card.pick.field === 'choice' && allowed.includes(card.pick.value))
  const key = JSON.stringify([view.room_id, view.viewer_id, phaseSeq, kind, cards.map(card => card.pick.value)])
  if (key !== grantKey) {
    grantKey = key
    pending = undefined
    feedback.textContent = ''
    choices.replaceChildren(...cards.map(card => {
      const label = document.createElement('label')
      const radio = document.createElement('input')
      radio.type = 'radio'
      radio.name = 'choice'
      radio.value = card.pick.value
      label.append(radio, document.createTextNode(card.alt))
      return label
    }))
  }
  ballot.hidden = !cards.length
  syncControls()
}

ballot.addEventListener('change', syncControls)
// WebView2 沙盒禁用表单提交，按钮通过宿主的消息协议交票。
seal.addEventListener('click', () => {
  const choice = choices.querySelector('input:checked')?.value
  if (ballot.hidden || !offer || pending || !offer.payload_schema.properties.choice.enum.includes(choice)) return
  pending = 'ballot-' + (++serial)
  syncControls()
  feedback.textContent = '正在密封提交…'
  parent.postMessage({
    type: 'action_submit', request_id: pending, action_type: offer.action_type,
    payload: { choice }, expected_phase_seq: phaseSeq,
  }, '*')
})

connectPanel(showBallot, result => {
  if (!pending || result.request_id !== pending) return
  // 成功后保持锁定，直到权威投影移除本席的交票动作。
  if (result.ok) {
    feedback.textContent = '已提交，等待收票回执。'
  } else {
    pending = undefined
    feedback.textContent = result.error || '交票失败，请重试。'
    syncControls()
  }
})
