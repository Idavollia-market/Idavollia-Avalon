/** 远征纪事。只从本帧公开记录制作票型和匿名任务结果，保留玩家正在查阅的轮次。 */
const roundSelect = document.getElementById('round')
const mission = document.getElementById('mission')
const team = document.getElementById('team')
const votes = document.getElementById('votes')
let currentView

function showRound() {
  const { players, public_state: state, round_num: current } = currentView
  const round = Number(roundSelect.value) || current
  for (const [index, chip] of document.querySelectorAll('#track button').entries()) {
    chip.setAttribute('aria-pressed', String(index + 1 === round))
  }
  const result = (state.missions ?? []).find(item => item.round === round)
  const history = (state.votes ?? []).filter(item => item.round === round)
  const label = '第 ' + round + ' 次远征'
  const names = ids => seatList(players.filter(player => ids.includes(player.actor_id)))

  mission.textContent = result
    ? label + (result.succeeded ? '成功' : '失败') + ' · ' + (result.team.length - result.fails) + ' 张成功，' + result.fails + ' 张失败'
    : label + ' · ' + state.quest_sizes[round - 1] + ' 名队员'
  if (!result && current === round && state.fails_needed > 1) {
    mission.textContent += ' · 需 ' + state.fails_needed + ' 张失败牌才失败'
  }
  const members = result?.team ?? (round === current ? state.team ?? [] : [])
  team.textContent = members.length ? '远征队　' + names(members) : ''

  const rows = history.slice().reverse().map(vote => {
    const row = document.createElement('li')
    const title = document.createElement('strong')
    title.textContent = '第 ' + vote.attempt + ' 次组队 · ' + (vote.passed ? '通过' : '否决')
    row.dataset.result = vote.passed ? 'passed' : 'rejected'
    row.append(title)
    for (const text of [
      '队长　' + names([vote.leader]),
      '提名　' + names(vote.team),
      '赞成　' + seatList(players.filter(p => vote.approvals[p.actor_id] === true)),
      '反对　' + seatList(players.filter(p => vote.approvals[p.actor_id] === false)),
    ]) {
      const line = document.createElement('p')
      line.textContent = text
      row.append(line)
    }
    return row
  })
  if (!rows.length) {
    const empty = document.createElement('li')
    empty.textContent = '本轮尚无已揭晓的表决。'
    rows.push(empty)
  }
  votes.replaceChildren(...rows)
}

roundSelect.addEventListener('change', showRound)
connectPanel(view => {
  if (currentView?.room_id !== view.room_id) roundSelect.value = ''
  currentView = view
  const state = view.public_state
  const missions = state.missions ?? []
  const wins = missions.filter(m => m.succeeded).length
  document.getElementById('situation').textContent =
    '成功 ' + wins + ' · 失败 ' + (missions.length - wins) + ' · 连续否决 ' + state.rejections
  const track = state.quest_sizes.map((size, index) => {
    const n = index + 1
    const result = missions.find(m => m.round === n)
    const chip = document.createElement('button')
    chip.type = 'button'
    chip.disabled = n > view.round_num
    const outcome = result ? (result.succeeded ? '成功' : '失败') : size + '人'
    chip.dataset.result = result ? (result.succeeded ? 'passed' : 'rejected') : 'pending'
    chip.textContent = n + '轮\n' + outcome
    chip.addEventListener('click', () => {
      roundSelect.value = n === view.round_num ? '' : String(n)
      showRound()
    })
    return chip
  })
  document.getElementById('track').replaceChildren(...track)
  // 复盘向前跳转或倒带时，同步可查轮次，同时保留仍有效的选择。
  while (roundSelect.options.length > view.round_num + 1) roundSelect.remove(roundSelect.options.length - 1)
  while (roundSelect.options.length <= view.round_num) {
    const number = roundSelect.options.length
    roundSelect.add(new Option('第 ' + number + ' 次远征', String(number)))
  }
  showRound()
})
