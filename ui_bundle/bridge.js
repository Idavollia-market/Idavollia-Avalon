/** 圆桌面板通信。各页面独立登记消息监听，并按 layout_mode 切换自动撑高或宿主视口模式。 */
function connectPanel(onView) {
  const main = document.querySelector('main')
  let heightMode = 'auto'
  let lastHeight = 0
  document.documentElement.dataset.layoutHeight = heightMode

  function reportHeight(force) {
    if (heightMode !== 'auto') return
    const height = Math.ceil(main.getBoundingClientRect().height)
    if (!Number.isFinite(height) || height <= 0) return
    if (force || lastHeight === 0 || Math.abs(height - lastHeight) >= 2) {
      lastHeight = height
      parent.postMessage({ type: 'resize', height }, '*')
    }
  }

  window.addEventListener('message', ({ source, data }) => {
    if (source !== parent || !data) return
    if (data.type === 'layout_mode') {
      heightMode = data.height === 'allocated' ? 'allocated' : 'auto'
      document.documentElement.dataset.layoutHeight = heightMode
      if (heightMode === 'auto') {
        lastHeight = 0
        requestAnimationFrame(() => reportHeight(true))
      }
    } else if (data.type === 'view_sync' && data.view) {
      onView(data.view, data.read_only !== false)
      requestAnimationFrame(() => reportHeight(false))
    }
  })
  new ResizeObserver(() => reportHeight(false)).observe(main)
  parent.postMessage({ type: 'ready' }, '*')
}

/** 递归遍历 Schema 1.3 布局树，返回全部舞台叶子组件。 */
function collectStageComponents(directives) {
  const result = []
  function walk(node) {
    if (!node || typeof node !== 'object') return
    if (node.kind === 'item' && node.content) {
      result.push(node.content)
    } else if ((node.kind === 'row' || node.kind === 'column') && Array.isArray(node.children)) {
      for (const child of node.children) walk(child)
    }
  }
  for (const directive of directives ?? []) {
    if (directive?.component === 'layout' && directive.root) walk(directive.root)
  }
  return result
}

/** 按当前帧中的公开座号和昵称列举玩家，兼容中途换名和复盘切席。 */
function seatList(players) {
  return players.map(player => player.seat_no + '号 ' + player.display_name).join('、') || '无'
}
