import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  ArrowCounterClockwise, CaretDown, CaretRight, Columns, Copy, Crop, Desktop,
  DeviceTablet, DownloadSimple, Eraser, Eye, EyeSlash, Image as ImageIcon, PaperPlaneTilt, Stack, X,
} from '@phosphor-icons/react'
import { corsMode } from '../appConfig.js'
import usePanZoom from '../hooks/usePanZoom.js'
import ImageCompareSlider from './ui/ImageCompareSlider.jsx'
import LiquidToggle from './ui/LiquidToggle.jsx'
import ModalShell from './ui/ModalShell.jsx'
import RulerSlider from './ui/RulerSlider.jsx'
import SegmentedControl from './ui/SegmentedControl.jsx'

const ROLE_LABELS = {
  background: { label: '背景', badgeClass: 'bg-sky-500/15 text-sky-700 dark:text-sky-300' },
  character: { label: '角色立绘', badgeClass: 'bg-primary/15 text-primary-ink' },
  effect: { label: '光效氛围', badgeClass: 'bg-amber-500/15 text-amber-700 dark:text-amber-300' },
  subject: { label: '主体图层', badgeClass: 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300' },
}

const BACKDROP_MODES = [
  { value: 'checker', label: '透明棋盘' },
  { value: 'dark', label: '纯黑底' },
  { value: 'light', label: '纯白底' },
]

const CHECKER_STYLE = {
  backgroundColor: '#d4d4dc',
  backgroundImage: 'linear-gradient(45deg,#c2c2cc 25%,transparent 25%),linear-gradient(-45deg,#c2c2cc 25%,transparent 25%),linear-gradient(45deg,transparent 75%,#c2c2cc 75%),linear-gradient(-45deg,transparent 75%,#c2c2cc 75%)',
  backgroundSize: '20px 20px',
  backgroundPosition: '0 0, 0 10px, 10px -10px, -10px 0',
}

export default function SceneLayerStudioDialog({ open, state, isNative, onPreviewChange, onExport, onOpenCrop, onSendToTablet, onClose }) {
  const [visibleSet, setVisibleSet] = useState(() => new Set())
  const [expandedGroups, setExpandedGroups] = useState(() => new Set())
  const [backdrop, setBackdrop] = useState('checker')
  const [trimBounds, setTrimBounds] = useState(true)
  const [compareMode, setCompareMode] = useState(false)
  const [previewFailed, setPreviewFailed] = useState(false)
  const [previewPending, setPreviewPending] = useState(false)
  const previewTimerRef = useRef(null), initializedForRef = useRef(null)
  const visibleSetRef = useRef(visibleSet)
  visibleSetRef.current = visibleSet

  useEffect(() => { setPreviewFailed(false); if (!state?.rendering && !previewTimerRef.current) setPreviewPending(false) }, [state?.previewUrl, state?.rendering])

  const manifest = state?.manifest ?? null
  const groups = useMemo(() => manifest?.groups ?? [], [manifest])
  const layers = useMemo(() => manifest?.layers ?? [], [manifest])

  const { zoom, pan, setZoom, reset: resetPanZoom, stageRef, panTargetRef, panHandlers } = usePanZoom({
    enabled: Boolean(open) && !compareMode, minZoom: 1, maxZoom: 4.5, wheelMode: 'multiplicative', doubleClickZoom: 2, resetKey: state?.wallpaperId,
  })

  useEffect(() => {
    if (!open || !manifest || !state?.wallpaperId) { if (!open) initializedForRef.current = null; return }
    const sessionKey = `${state.wallpaperId}:${layers.length}`
    if (initializedForRef.current === sessionKey) return
    initializedForRef.current = sessionKey
    setVisibleSet(new Set(layers.filter(l => l.defaultVisible).map(l => l.index)))
    resetPanZoom(); setCompareMode(false); setTrimBounds(true)
    setExpandedGroups(groups.length <= 3 ? new Set(groups.map(g => g.key)) : new Set())
  }, [groups, layers, manifest, open, resetPanZoom, state?.wallpaperId])

  useEffect(() => {
    if (!open) {
      setPreviewPending(false)
      if (previewTimerRef.current) { globalThis.clearTimeout(previewTimerRef.current); previewTimerRef.current = null }
    }
    return () => { if (previewTimerRef.current) { globalThis.clearTimeout(previewTimerRef.current); previewTimerRef.current = null } }
  }, [open])

  const commitVisibleSet = useCallback(nextSet => {
    setVisibleSet(nextSet)
    if (!state?.wallpaperId) return
    setPreviewPending(true)
    if (previewTimerRef.current) globalThis.clearTimeout(previewTimerRef.current)
    previewTimerRef.current = globalThis.setTimeout(() => { previewTimerRef.current = null; onPreviewChange?.(state.wallpaperId, [...nextSet]) }, 55)
  }, [onPreviewChange, state?.wallpaperId])

  const toggleGroupExpanded = useCallback(key => setExpandedGroups(prev => { const n = new Set(prev); if (n.has(key)) n.delete(key); else n.add(key); return n }), [])
  const toggleGroup = useCallback(g => { const cur = visibleSetRef.current; const anyOn = g.layerIndices.some(i => cur.has(i)); const n = new Set(cur); g.layerIndices.forEach(i => (anyOn ? n.delete(i) : n.add(i))); commitVisibleSet(n) }, [commitVisibleSet])
  const toggleLayer = useCallback(i => { const n = new Set(visibleSetRef.current); if (n.has(i)) n.delete(i); else n.add(i); commitVisibleSet(n) }, [commitVisibleSet])
  const stripBackgroundAndEffects = useCallback(() => {
    const bgOrFx = new Set()
    groups.forEach(g => { if (g.role === 'background' || g.role === 'effect') g.layerIndices.forEach(i => bgOrFx.add(i)) })
    setTrimBounds(true)
    commitVisibleSet(new Set(layers.filter(l => !bgOrFx.has(l.index) && (l.defaultVisible || l.role === 'character')).map(l => l.index)))
  }, [commitVisibleSet, groups, layers])

  const includeBackground = useMemo(() => groups.filter(g => g.role === 'background').some(g => g.layerIndices.some(i => visibleSet.has(i))), [groups, visibleSet])
  const characterGroups = useMemo(() => groups.filter(g => g.role === 'character' || g.role === 'subject'), [groups])
  const layerByIndex = useMemo(() => new Map(layers.map(l => [l.index, l])), [layers])
  const baselineUrl = state?.baselinePreviewUrl || ''
  const canvasRatio = manifest?.canvasWidth > 0 && manifest?.canvasHeight > 0 ? manifest.canvasWidth / manifest.canvasHeight : 16 / 9
  const stageStyle = backdrop === 'checker' ? CHECKER_STYLE : { backgroundColor: backdrop === 'dark' ? '#111118' : '#f7f7fb' }
  const actionDisabled = !isNative || !manifest || visibleSet.size === 0

  return (
    <ModalShell
      open={Boolean(open)} onClose={onClose} priority={50} variant="large" ariaLabel="2D 壁纸图层拆解"
      backdropClassName="z-55 bg-black/60 p-4 backdrop-blur-[3px]"
      panelClassName="flex h-[88vh] w-full max-w-6xl flex-col overflow-hidden rounded-[22px] border border-base-300 bg-base-100 text-base-content shadow-2xl"
    >
      <header className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-b border-base-300/70 px-5 py-3.5 sm:px-6 sm:py-4">
        <div className="flex min-w-0 flex-1 items-center gap-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-primary/14 text-primary-ink"><Stack size={19} weight="bold" /></div>
          <div className="min-w-0">
            <h2 className="truncate text-base font-semibold">图层拆解 · {state?.title || '正在解析图层'}</h2>
            <p className="text-xs text-base-content/68">
              {manifest ? `${manifest.canvasWidth} × ${manifest.canvasHeight} 原画布 · 共 ${layers.length} 个可拆图层（已开 ${visibleSet.size} 层）` : '正在读取场景图层…'}
            </p>
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {baselineUrl && state?.previewUrl ? (
            <button type="button" className={`btn btn-xs h-8 rounded-full px-3 ${compareMode ? 'btn-primary' : 'btn-ghost border border-base-300'}`} onClick={() => setCompareMode(p => !p)}>
              <Columns size={13} weight="bold" /><span>{compareMode ? '退出对比' : '原图对比'}</span>
            </button>
          ) : null}
          <SegmentedControl variant="pill" options={BACKDROP_MODES} value={backdrop} onChange={setBackdrop} ariaLabel="画布底色" />
          <button type="button" className="btn btn-ghost btn-sm h-8 w-8 min-w-0 px-0" aria-label="关闭图层拆解" onClick={onClose}><X size={16} weight="bold" /></button>
        </div>
      </header>

      <div className="flex min-h-0 flex-1 flex-col overflow-hidden lg:flex-row">
        <div
          ref={stageRef} data-lens-surface="studio" data-lens-checker={backdrop === 'checker' ? 'true' : undefined}
          className="relative flex min-h-0 min-w-0 flex-1 items-center justify-center overflow-hidden border-b border-base-300/70 lg:border-r lg:border-b-0"
          style={{ ...stageStyle, cursor: zoom > 1 && !compareMode ? 'grab' : 'default' }}
          {...(compareMode ? {} : panHandlers)}
        >
          {visibleSet.size === 0 && state?.manifest ? null : compareMode && baselineUrl && state?.previewUrl ? (
            <div className="h-full w-full p-5">
              <ImageCompareSlider beforeSrc={baselineUrl} afterSrc={state.previewUrl} beforeLabel="原图" afterLabel="当前拆解" fitContainer canvasRatio={canvasRatio} surfaceClassName="border-base-content/18 bg-transparent shadow-2xl" />
            </div>
          ) : state?.previewUrl && !previewFailed ? (
            <img ref={panTargetRef} src={state.previewUrl} crossOrigin={corsMode(state.previewUrl)} alt={state.title || '图层预览'} draggable={false} onError={() => setPreviewFailed(true)} className="max-h-full max-w-full object-contain select-none" style={zoom > 1 ? { transform: `translate3d(${pan.x}px, ${pan.y}px, 0) scale(${zoom})`, transformOrigin: 'center center' } : undefined} />
          ) : previewFailed ? (
            <div className="flex flex-col items-center gap-2 text-base-content/70">
              <span className="text-sm">预览图加载中断，请点击下方重试重绘</span>
              <button type="button" className="btn btn-xs btn-primary rounded-full" onClick={() => { setPreviewFailed(false); commitVisibleSet(new Set(visibleSetRef.current)) }}>重新生成预览</button>
            </div>
          ) : (
            <div className="flex flex-col items-center gap-3 text-base-content/75">
              <span className="loading loading-spinner loading-md text-primary-ink" />
              <span className="text-sm">正在加载图层预览…</span>
            </div>
          )}

          {state?.rendering ? (
            <div className="pointer-events-none absolute top-3 left-3 inline-flex items-center gap-2 rounded-full bg-black/62 px-3 py-1.5 text-xs font-medium text-white backdrop-blur-md">
              <span className="loading loading-spinner loading-xs" />正在实时重绘图层…
            </div>
          ) : null}

          {state?.manifest && !state?.loading && visibleSet.size === 0 ? (
            <div className="pointer-events-none absolute rounded-2xl bg-base-100/86 px-4 py-2.5 text-sm shadow-lg backdrop-blur-md">所有图层均已关闭，请在右侧勾选角色或底图</div>
          ) : null}

          {!compareMode && visibleSet.size > 0 && state?.previewUrl ? (
            <div className="absolute bottom-3 left-1/2 flex -translate-x-1/2 items-center gap-2">
              <RulerSlider label="画布缩放" min={100} max={400} step={5} majorEvery={10} spacing={7} unit="%" value={Math.round(zoom * 100)} onChange={pct => setZoom(pct / 100)} />
              {zoom > 1 ? <button type="button" className="btn btn-xs rounded-full border border-base-300/80 bg-base-100/88 px-2.5 shadow-lg backdrop-blur-xl" onClick={resetPanZoom}>1:1</button> : null}
            </div>
          ) : null}
        </div>

        <aside className="flex h-64 w-full shrink-0 flex-col bg-base-200/35 lg:h-auto lg:w-92">
          <div className="flex shrink-0 flex-wrap items-center gap-1.5 border-b border-base-300/60 px-4 py-3">
            <button type="button" className="btn btn-xs btn-ghost rounded-full" disabled={!manifest} onClick={() => commitVisibleSet(new Set(layers.filter(l => l.defaultVisible).map(l => l.index)))}><ArrowCounterClockwise size={13} weight="bold" />还原默认</button>
            <button type="button" className="btn btn-xs btn-primary rounded-full" disabled={!manifest} onClick={stripBackgroundAndEffects}><Eraser size={13} weight="bold" />去背景纯立绘</button>
            <button type="button" className="btn btn-xs btn-ghost rounded-full" disabled={!manifest} onClick={() => commitVisibleSet(new Set())}>全关</button>
          </div>

          <div className="wp-subtle-scroll flex-1 space-y-2 overflow-y-auto p-3">
            {groups.map(group => {
              const activeCount = group.layerIndices.filter(idx => visibleSet.has(idx)).length
              const allOff = activeCount === 0, expanded = expandedGroups.has(group.key)
              const roleMeta = ROLE_LABELS[group.role] || ROLE_LABELS.subject
              return (
                <div key={group.key} className={`rounded-2xl border transition-colors ${allOff ? 'border-base-300/50 bg-base-100/45 opacity-75' : 'border-base-300/80 bg-base-100 shadow-xs'}`}>
                  <div className="flex items-center gap-2 px-3 py-2.5">
                    <button type="button" aria-expanded={expanded} aria-label={expanded ? `收起 ${group.title} 子图层` : `展开 ${group.title} 子图层`} className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-lg text-base-content/68 hover:bg-base-content/8" onClick={() => toggleGroupExpanded(group.key)}>
                      {expanded ? <CaretDown size={13} weight="bold" /> : <CaretRight size={13} weight="bold" />}
                    </button>
                    <button type="button" aria-label={allOff ? `显示 ${group.title}` : `隐藏 ${group.title}`} className={`inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-full transition-colors ${allOff ? 'bg-base-content/8 text-base-content/65 hover:bg-base-content/15' : 'bg-primary/14 text-primary-ink hover:bg-primary/22'}`} onClick={() => toggleGroup(group)}>
                      {allOff ? <EyeSlash size={14} weight="bold" /> : <Eye size={14} weight="bold" />}
                    </button>
                    <button type="button" aria-expanded={expanded} className="min-w-0 flex-1 cursor-pointer bg-transparent p-0 text-left rounded-lg" onClick={() => toggleGroupExpanded(group.key)}>
                      <div className="flex items-center gap-1.5">
                        <span className="truncate text-sm font-semibold">{group.title}</span>
                        <span className={`shrink-0 rounded-full px-1.5 py-0.5 text-[11px] font-semibold ${roleMeta.badgeClass}`}>{roleMeta.label}</span>
                      </div>
                      <p className="text-[11px] text-base-content/68">{activeCount}/{group.layerIndices.length} 个子图层开启</p>
                    </button>
                    <button type="button" className="btn btn-xs btn-ghost h-6 min-h-0 px-2 text-[11px]" onClick={() => commitVisibleSet(new Set(group.layerIndices))}>独显</button>
                    {group.role !== 'background' ? (
                      <button type="button" className="btn btn-xs btn-ghost h-6 min-h-0 px-2 text-[11px] text-primary-ink" disabled={!isNative} onClick={() => onExport?.({ mode: 'group', groupKey: group.key, layerIndices: [...visibleSet], trimBounds, includeBackground: false })}>
                        <DownloadSimple size={12} weight="bold" />立绘
                      </button>
                    ) : null}
                  </div>
                  {expanded ? (
                    <div className="space-y-1 border-t border-base-300/50 px-3 py-2">
                      {group.layerIndices.map(layerIdx => {
                        const layer = layerByIndex.get(layerIdx)
                        if (!layer) return null
                        const checked = visibleSet.has(layerIdx)
                        return (
                          <label key={layerIdx} className="flex cursor-pointer items-center justify-between gap-2 rounded-lg px-2 py-1 text-xs hover:bg-base-content/6">
                            <span className="flex min-w-0 items-center gap-2">
                              <input type="checkbox" className="checkbox checkbox-xs checkbox-primary shrink-0" checked={checked} onChange={() => toggleLayer(layerIdx)} />
                              <span className={`break-words ${checked ? 'text-base-content' : 'text-base-content/60 line-through'}`}>{layer.name}</span>
                            </span>
                            <span className="flex shrink-0 items-center gap-1">
                              {!layer.defaultVisible ? <span className="rounded bg-amber-500/15 px-1.5 py-0.5 text-[11px] text-amber-700 dark:text-amber-300">原隐藏</span> : null}
                              {layer.hasPuppetMesh ? <span className="rounded bg-primary/12 px-1.5 py-0.5 text-[11px] text-primary-ink">网格</span> : null}
                            </span>
                          </label>
                        )
                      })}
                    </div>
                  ) : null}
                </div>
              )
            })}
          </div>
        </aside>
      </div>

      <footer className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-t border-base-300/70 bg-base-100 px-6 py-3.5">
        <div className="flex items-center gap-2.5 text-xs font-medium text-base-content/80">
          <LiquidToggle size="sm" checked={trimBounds} ariaLabel="导出透明立绘时自动裁切周围空白" onChange={setTrimBounds} />
          <span>导出透明立绘时自动裁切周围空白</span>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <button type="button" className="btn btn-ghost btn-sm" disabled={actionDisabled} onClick={() => onExport?.({ mode: 'copy', layerIndices: [...visibleSet], trimBounds, includeBackground })}><Copy size={15} weight="bold" />复制透明图</button>
          {onOpenCrop && state?.previewUrl ? (
            <button
              type="button" className="btn btn-ghost btn-sm" disabled={!manifest || !visibleSet.size || Boolean(state?.loading || state?.rendering || previewPending)}
              onClick={() => onOpenCrop({ src: state.previewUrl, heading: `${state.title || '拆解立绘'} · 比例裁切`, suggestedName: `${state.title || 'scene'}_立绘`, sourceKind: 'studio', layerIndices: [...visibleSet], trimBounds: false, includeBackground, nativeSize: manifest?.canvasWidth > 0 && manifest?.canvasHeight > 0 ? { w: manifest.canvasWidth, h: manifest.canvasHeight } : null })}
            >
              <Crop size={15} weight="bold" />比例裁切
            </button>
          ) : null}
          <button type="button" className="btn btn-ghost btn-sm" disabled={actionDisabled} onClick={() => onExport?.({ mode: 'set-desktop', layerIndices: [...visibleSet], trimBounds: false, includeBackground: true })}><Desktop size={15} weight="bold" />设为桌面</button>
          {characterGroups.length >= 2 ? (
            <button type="button" className="btn btn-outline btn-primary btn-sm" disabled={!isNative || !manifest} onClick={() => onExport?.({ mode: 'all-characters', layerIndices: [...visibleSet], trimBounds, includeBackground: false })}>
              <ImageIcon size={15} weight="bold" />一键导出全部角色立绘 ({characterGroups.length})
            </button>
          ) : null}
          <div className="wv-utility-island" role="group" aria-label="发送拆解图到平板">
            <button type="button" className="wv-utility-island__btn text-primary-ink" disabled={actionDisabled} onClick={() => onSendToTablet?.({ layerIndices: [...visibleSet], trimBounds, includeBackground, targetMode: 'vault' })}><PaperPlaneTilt size={13} weight="bold" /><span>发到 iPad</span></button>
            <span className="wv-utility-island__divider" aria-hidden="true" />
            <span className="tooltip tooltip-top inline-flex items-center" data-tip="推至 iPad 剪贴板">
              <button type="button" aria-label="推至 iPad 剪贴板" className="wv-utility-island__btn wv-utility-island__btn--icon text-primary-ink" disabled={actionDisabled} onClick={() => onSendToTablet?.({ layerIndices: [...visibleSet], trimBounds, includeBackground, targetMode: 'clipboard' })}><DeviceTablet size={15} weight="bold" /></button>
            </span>
          </div>
          <button type="button" className="btn btn-primary btn-sm" disabled={actionDisabled} onClick={() => onExport?.({ mode: 'composite', layerIndices: [...visibleSet], trimBounds, includeBackground })}><DownloadSimple size={15} weight="bold" />导出当前拆解 PNG</button>
        </div>
      </footer>
    </ModalShell>
  )
}
