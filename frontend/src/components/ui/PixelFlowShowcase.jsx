import { useState } from 'react'
import { ArrowsClockwise, FolderOpen, MagnifyingGlass } from '@phosphor-icons/react'
import PixelFlowField from './PixelFlowField.jsx'

function ScatterCircleButton({ onScatter, spinCount = 0, compact = false }) {
  return (
    <button
      type="button"
      aria-label="打散重组"
      onClick={onScatter}
      className={`pointer-events-auto inline-flex items-center justify-center rounded-full border border-base-300/80 bg-base-100/82 text-base-content/72 shadow-sm backdrop-blur-md transition-colors hover:bg-base-100 hover:text-base-content active:scale-95 cursor-pointer ${
        compact ? 'h-7 w-7' : 'h-8 w-8'
      }`}
    >
      <ArrowsClockwise
        size={compact ? 13 : 15}
        weight="bold"
        style={{
          transform: `rotate(${spinCount * 360}deg)`,
          transition: 'transform 620ms cubic-bezier(0.22, 1, 0.36, 1)',
        }}
      />
    </button>
  )
}

export function AboutBrandPixelBanner({
  isDark = false,
  accentColor = '#7c3aed',
  checkingUpdate = false,
}) {
  const [scatterSignal, setScatterSignal] = useState(0)

  return (
    <PixelFlowField
      text="WALLPULL"
      cellSize={6}
      isDark={isDark}
      accentColor={accentColor}
      turbulent={checkingUpdate}
      scatterSignal={scatterSignal}
      verticalOffsetRatio={0}
      fontScale={1.04}
      className="h-[164px] w-full rounded-2xl"
    >
      <div className="pointer-events-none flex h-full items-end justify-end p-2.5">
        <ScatterCircleButton
          compact
          spinCount={scatterSignal}
          onScatter={() => setScatterSignal(prev => prev + 1)}
        />
      </div>
    </PixelFlowField>
  )
}

export function EmptyGalleryPixelStage({
  variant = 'no-match', // 'no-match' | 'empty-library'
  displayText = 'WallPull PC',
  isDark = false,
  accentColor = '#7c3aed',
  matchedSkippedEntry = null,
  onOpenSkippedFolder = null,
  onResetFilters = null,
  onOpenSettings = null,
  onRequestScan = null,
}) {
  const [scatterSignal, setScatterSignal] = useState(0)
  const isNoMatch = variant === 'no-match'
  const showSkippedMatch = isNoMatch && Boolean(matchedSkippedEntry)
  const resolvedText = String(displayText || '').trim() || 'WallPull PC'

  return (
    <div className="flex flex-1 flex-col py-2">
      <PixelFlowField
        text={resolvedText}
        cellSize={9}
        isDark={isDark}
        accentColor={accentColor}
        scatterSignal={scatterSignal}
        verticalOffsetRatio={-0.16}
        fontScale={0.96}
        className="flex min-h-[380px] flex-1 flex-col rounded-2xl"
      >
        <div className="pointer-events-none relative flex h-full flex-col justify-end p-4 sm:p-5">
          <div className="flex flex-1 items-end justify-center pb-5 pt-24 sm:pb-7">
            <div className="pointer-events-auto flex max-w-md flex-col items-center gap-3 rounded-2xl border border-base-300/80 bg-base-100/82 px-6 py-5 text-center shadow-lg backdrop-blur-xl">
              <div className="flex h-11 w-11 items-center justify-center rounded-xl bg-base-200/90 text-base-content/65">
                {isNoMatch ? (
                  <MagnifyingGlass size={22} weight="regular" />
                ) : (
                  <FolderOpen size={22} weight="regular" />
                )}
              </div>

              <div className="min-w-0">
                <p className="text-[15px] font-semibold text-base-content break-words">
                  {showSkippedMatch
                    ? `已定位工坊项目 ${matchedSkippedEntry.workshopId || ''}`.trim()
                    : isNoMatch
                      ? '没有匹配的壁纸'
                      : '未发现可展示的本机壁纸'}
                </p>
                <p className="mt-1 text-xs leading-relaxed text-base-content/65 break-words">
                  {showSkippedMatch
                    ? `「${matchedSkippedEntry.title || matchedSkippedEntry.workshopId}」未能提取可展示的原图或视频（${matchedSkippedEntry.message || '暂不支持的壁纸格式'}）。`
                    : isNoMatch
                      ? '换个关键词试试，或一键清空当前筛选条件回到完整画廊。'
                      : '请确认 Wallpaper Engine 创意工坊目录已正确配置后重新扫描。'}
                </p>
              </div>

              <div className="mt-0.5 flex flex-wrap items-center justify-center gap-2">
                {showSkippedMatch ? (
                  <>
                    {onOpenSkippedFolder ? (
                      <button
                        type="button"
                        className="btn btn-primary btn-sm"
                        onClick={() => onOpenSkippedFolder(matchedSkippedEntry)}
                      >
                        打开原文件夹
                      </button>
                    ) : null}
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      onClick={() => onResetFilters?.()}
                    >
                      清除全部筛选条件
                    </button>
                  </>
                ) : isNoMatch ? (
                  <button
                    type="button"
                    className="btn btn-primary btn-sm"
                    onClick={() => onResetFilters?.()}
                  >
                    清除全部筛选条件
                  </button>
                ) : (
                  <>
                    <button
                      type="button"
                      className="btn btn-primary btn-sm"
                      onClick={() => onOpenSettings?.()}
                    >
                      前往设置检测目录
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      onClick={() => onRequestScan?.()}
                    >
                      重新扫描
                    </button>
                  </>
                )}
              </div>
            </div>
          </div>

          <div className="absolute bottom-3.5 right-3.5 sm:bottom-4 sm:right-4">
            <ScatterCircleButton
              spinCount={scatterSignal}
              onScatter={() => setScatterSignal(prev => prev + 1)}
            />
          </div>
        </div>
      </PixelFlowField>
    </div>
  )
}
