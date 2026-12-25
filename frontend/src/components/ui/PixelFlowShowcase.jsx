import { useState } from 'react'
import { ArrowsClockwise, FolderOpen, MagnifyingGlass } from '@phosphor-icons/react'
import PixelFlowField from './PixelFlowField.jsx'
import { useI18n } from '../../i18n/index.jsx'

function ScatterCircleButton({ onScatter, spinCount = 0, compact = false }) {
  const { t } = useI18n()
  return (
    <button
      type="button" aria-label={t.emptyScatter} onClick={onScatter}
      className={`pointer-events-auto inline-flex items-center justify-center rounded-full border border-base-300/80 bg-base-100/82 text-base-content/72 shadow-sm backdrop-blur-md transition-colors hover:bg-base-100 hover:text-base-content active:scale-95 cursor-pointer ${compact ? 'h-7 w-7' : 'h-8 w-8'}`}
    >
      <ArrowsClockwise size={compact ? 13 : 15} weight="bold" style={{ transform: `rotate(${spinCount * 360}deg)`, transition: 'transform 620ms cubic-bezier(0.22, 1, 0.36, 1)' }} />
    </button>
  )
}

export function AboutBrandPixelBanner({ isDark = false, accentColor = '#7c3aed', checkingUpdate = false, compact = false }) {
  const [scatterSignal, setScatterSignal] = useState(0)
  return (
    <PixelFlowField text="WALLPULL" cellSize={compact ? 5 : 6} isDark={isDark} accentColor={accentColor} turbulent={checkingUpdate} scatterSignal={scatterSignal} verticalOffsetRatio={0} fontScale={1.04} className={`${compact ? 'h-[112px]' : 'h-[164px]'} w-full rounded-2xl`}>
      <div className="pointer-events-none flex h-full items-end justify-end p-2.5">
        <ScatterCircleButton compact spinCount={scatterSignal} onScatter={() => setScatterSignal(p => p + 1)} />
      </div>
    </PixelFlowField>
  )
}

export function EmptyGalleryPixelStage({
  variant = 'no-match', displayText = 'WallPull PC', isDark = false, accentColor = '#7c3aed',
  matchedSkippedEntry = null, onOpenSkippedFolder = null, onResetFilters = null, onOpenSettings = null, onRequestScan = null,
}) {
  const { t } = useI18n()
  const [scatterSignal, setScatterSignal] = useState(0)
  const isNoMatch = variant === 'no-match'
  const showSkipped = isNoMatch && Boolean(matchedSkippedEntry)

  return (
    <div className="flex flex-1 flex-col py-2">
      <PixelFlowField text={String(displayText || '').trim() || 'WallPull PC'} cellSize={9} isDark={isDark} accentColor={accentColor} scatterSignal={scatterSignal} verticalOffsetRatio={-0.16} fontScale={0.96} className="flex min-h-[380px] flex-1 flex-col rounded-2xl">
        <div className="pointer-events-none relative flex h-full flex-col justify-end p-4 sm:p-5">
          <div className="flex flex-1 items-end justify-center pb-5 pt-24 sm:pb-7">
            <div className="pointer-events-auto flex max-w-md flex-col items-center gap-3 rounded-2xl border border-base-300/80 bg-base-100/82 px-6 py-5 text-center shadow-lg backdrop-blur-xl">
              <div className="flex h-11 w-11 items-center justify-center rounded-xl bg-base-200/90 text-base-content/65">
                {isNoMatch ? <MagnifyingGlass size={22} weight="regular" /> : <FolderOpen size={22} weight="regular" />}
              </div>
              <div className="min-w-0">
                <p className="text-[15px] font-semibold text-base-content break-words">
                  {showSkipped ? t.emptySkippedTitle(matchedSkippedEntry.workshopId) : isNoMatch ? t.emptyNoMatchTitle : t.emptyLibTitle}
                </p>
                <p className="mt-1 text-xs leading-relaxed text-base-content/65 break-words">
                  {showSkipped
                    ? t.emptySkippedDesc(matchedSkippedEntry.title || matchedSkippedEntry.workshopId, matchedSkippedEntry.message)
                    : isNoMatch
                      ? t.emptyNoMatchDesc
                      : t.emptyLibDesc}
                </p>
              </div>
              <div className="mt-0.5 flex flex-wrap items-center justify-center gap-2">
                {showSkipped ? (
                  <>
                    {onOpenSkippedFolder ? <button type="button" className="btn btn-primary btn-sm" onClick={() => onOpenSkippedFolder(matchedSkippedEntry)}>{t.emptyOpenDir}</button> : null}
                    <button type="button" className="btn btn-ghost btn-sm" onClick={() => onResetFilters?.()}>{t.emptyResetFilters}</button>
                  </>
                ) : isNoMatch ? (
                  <button type="button" className="btn btn-primary btn-sm" onClick={() => onResetFilters?.()}>{t.emptyResetFilters}</button>
                ) : (
                  <>
                    <button type="button" className="btn btn-primary btn-sm" onClick={() => onOpenSettings?.()}>{t.emptyOpenSettings}</button>
                    <button type="button" className="btn btn-ghost btn-sm" onClick={() => onRequestScan?.()}>{t.rescan}</button>
                  </>
                )}
              </div>
            </div>
          </div>
          <div className="absolute bottom-3.5 right-3.5 sm:bottom-4 sm:right-4">
            <ScatterCircleButton spinCount={scatterSignal} onScatter={() => setScatterSignal(p => p + 1)} />
          </div>
        </div>
      </PixelFlowField>
    </div>
  )
}
