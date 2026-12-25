/** 收票处。仅展示本人回执，依据本席已获准的牌桌点选项预填密封票。 */
const ballot = document.getElementById('ballot')
const fields = ballot.querySelector('fieldset')
const choices = document.getElementById('choices')
const receipts = document.getElementById('receipts')
const feedback = document.getElementById('feedback')
let offer
let phaseSeq
let grantKey
const ballotDraft = window.connectDraft((state, message) => {
  fields.disabled = !!state.busy
  for (const radio of choices.querySelectorAll('input')) {
    radio.checked = state.action_type === offer?.action_type && radio.value === state.payload?.choice
  }
  feedback.textContent = message
})

function choiceValues(schema) {
  const field = schema?.properties?.choice
  if (Array.isArray(field?.enum)) return field.enum
  if (Array.isArray(field?.oneOf)) return field.oneOf.map(entry => entry.const)
  return []
}

function showBallot(view, readOnly) {
  const mission = view.phase === 'quest'
  const kind = mission ? 'mission' : 'vote'
  const { team = [] } = view.public_state
  const voters = mission ? view.players.filter(p => team.includes(p.actor_id)) : view.players
  document.getElementById('title').textContent = mission ? '圣杯试炼' : '组队表决'
  const sealed = !readOnly && typeof view.private_state?.own_ballot === 'boolean'
  const receipt = mission ? ['失败', '成功'] : ['反对', '赞成']
  document.getElementById('count').textContent = sealed
    ? '已提交「' + receipt[Number(view.private_state.own_ballot)] + '」，等待收齐'
    : '共 ' + voters.length + ' 席，收齐后揭晓'
  receipts.replaceChildren(...voters.map(player => {
    const item = document.createElement('li')
    const done = sealed && player.actor_id === view.viewer_id
    item.dataset.sealed = String(done)
    item.textContent = seatList([player]) + (done ? ' · 已交' : '')
    return item
  }))

  phaseSeq = view.phase_seq
  offer = readOnly || sealed ? undefined : view.allowed_actions.find(action => action.action_type === kind)
  const leaves = collectStageComponents(view.ui_directives)
  const table = leaves.find(item => item.component === 'table_scene')
  const hand = table?.zones.find(zone => zone.slot === 'hand')
  const allowed = choiceValues(offer?.payload_schema)
  const cards = (hand?.cards ?? []).filter(card =>
    allowed.includes(card.value))
  const key = JSON.stringify([view.room_id, view.viewer_id, readOnly, phaseSeq, kind, cards.map(card => card.value)])
  if (key !== grantKey) {
    grantKey = key
    feedback.textContent = ''
    choices.replaceChildren(...cards.map(card => {
      const label = document.createElement('label')
      const radio = document.createElement('input')
      radio.type = 'radio'
      radio.name = 'choice'
      radio.value = card.value
      label.append(radio, document.createTextNode(card.alt))
      return label
    }))
  }
  ballot.hidden = !cards.length
  fields.disabled = ballotDraft.busy
}

ballot.addEventListener('change', () => {
  const choice = choices.querySelector('input:checked')?.value
  if (ballot.hidden || !offer || !choiceValues(offer.payload_schema).includes(choice)) return
  ballotDraft.update(offer.action_type, { choice })
})

connectPanel(showBallot)
