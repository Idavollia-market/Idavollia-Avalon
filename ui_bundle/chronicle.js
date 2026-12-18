/** 远征纪事。只从本帧公开记录制作票型和匿名任务结果，保留玩家正在查阅的轮次。 */
const roundSelect = document.getElementById('round')
const mission = document.getElementById('mission')
const team = document.getElementById('team')
const votes = document.getElementById('votes')
let currentView

function showRound() {
  const { players, public_state: state, round_num: current } = currentView
  const round = Number(roundSelect.value) || current
  const result = (state.missions ?? []).find(item => item.round === round)
  const history = (state.votes ?? []).filter(item => item.round === round)
  const label = '第 ' + round + ' 次远征'
  const names = ids => seatList(players.filter(player => ids.includes(player.actor_id)))

  mission.textContent = result
    ? label + (result.succeeded ? '成功' : '失败') + ' · ' + (result.team.length - result.fails) + ' 张成功，' + result.fails + ' 张失败'
    : label + ' · ' + state.quest_sizes[round - 1] + ' 名队员'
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
  currentView = view
  // 复盘向前跳转或倒带时，同步可查轮次，同时保留仍有效的选择。
  while (roundSelect.options.length > view.round_num + 1) roundSelect.remove(roundSelect.options.length - 1)
  while (roundSelect.options.length <= view.round_num) {
    const number = roundSelect.options.length
    roundSelect.add(new Option('第 ' + number + ' 次远征', String(number)))
  }
  showRound()
})
