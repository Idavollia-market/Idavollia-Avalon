/** 圆桌面板通信。各页面独立登记消息监听，向宿主报告内容高度。 */
function connectPanel(onView, onResult) {
  const main = document.querySelector('main')
  let lastHeight = 0
  function reportHeight() {
    const height = Math.ceil(main.getBoundingClientRect().height)
    if (height !== lastHeight) {
      lastHeight = height
      parent.postMessage({ type: 'resize', height }, '*')
    }
  }

  window.addEventListener('message', ({ source, data }) => {
    if (source !== parent || !data) return
    if (data.type === 'view_sync' && data.view) {
      onView(data.view, data.read_only !== false)
    } else if (data.type === 'action_result' && onResult) {
      onResult(data)
    }
  })
  new ResizeObserver(reportHeight).observe(main)
  parent.postMessage({ type: 'ready' }, '*')
}

/** 按当前帧中的公开座号和昵称列举玩家，兼容中途换名和复盘切席。 */
function seatList(players) {
  return players.map(player => player.seat_no + '号 ' + player.display_name).join('、') || '无'
}
