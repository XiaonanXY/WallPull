import { X } from '@phosphor-icons/react'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import { arcMotion } from '../arc/arcMotion.js'
import AppIcon from './AppIcon.jsx'
import ModalShell from './ModalShell.jsx'

/**
 * Shared Apple-style sidebar + detail pane modal shell used by SettingsPage & SuperToolboxDialog.
 * Instant tab switch (zero blocking exit wait) with subtle hidden scrollbars.
 */
export default function SidebarModalShell({
  open = false,
  onClose,
  priority = 50,
  ariaLabel,
  closeAriaLabel = '关闭',
  navAriaLabel,
  backdropClassName = 'z-55 bg-black/50 p-4 sm:p-6',
  panelClassName = '',
  sidebarClassName = 'md:w-[200px]',
  sidebarHeader,
  sections = [],
  activeSection,
  onSelectSection,
  pillLayoutId,
  renderSectionAccessory,
  headerExtra = null,
  topBanner = null,
  footer = null,
  bodyClassName = 'px-6 py-4',
  children,
}) {
  const reduceMotion = useReducedMotion()
  const activeMeta = sections.find(s => s.id === activeSection) || sections[0]

  return (
    <ModalShell
      open={open}
      onClose={onClose}
      priority={priority}
      variant="large"
      ariaLabel={ariaLabel}
      backdropClassName={backdropClassName}
      panelClassName={`flex flex-col overflow-hidden rounded-[22px] border border-base-300/80 bg-base-100 text-base-content shadow-2xl md:flex-row ${panelClassName}`}
    >
      <aside className={`flex shrink-0 flex-col border-b border-base-300/60 bg-base-200/48 md:border-r md:border-b-0 ${sidebarClassName}`}>
        {sidebarHeader}
        <nav
          className="wp-subtle-scroll flex flex-row gap-1 overflow-x-auto px-3 pb-3 md:flex-1 md:flex-col md:overflow-x-visible md:overflow-y-auto md:pb-4"
          aria-label={navAriaLabel}
        >
          {sections.map(sec => {
            const Icon = sec.icon
            const isActive = activeSection === sec.id
            return (
              <button
                key={sec.id}
                type="button"
                aria-current={isActive ? 'page' : undefined}
                onClick={() => onSelectSection?.(sec.id)}
                className={`relative flex shrink-0 items-center justify-between gap-2 overflow-hidden rounded-xl px-3 py-2 text-left text-[13.5px] leading-none font-medium transition-colors ${
                  isActive
                    ? 'text-primary-content'
                    : 'text-base-content/75 hover:bg-base-content/6 hover:text-base-content'
                }`}
              >
                {isActive ? (
                  <motion.span
                    layoutId={pillLayoutId}
                    className="absolute inset-0 rounded-xl bg-primary shadow-xs"
                    transition={
                      reduceMotion
                        ? { duration: 0.08 }
                        : arcMotion.spring.snappy
                    }
                  />
                ) : null}
                <span className="relative z-10 flex items-center gap-2.5">
                  {sec.iconName ? <AppIcon name={sec.iconName} size={17} /> : <Icon size={16} weight="regular" />}
                  <span>{sec.label}</span>
                </span>
                {renderSectionAccessory?.(sec, isActive) ?? null}
              </button>
            )
          })}
        </nav>
      </aside>

      <div className="relative flex min-h-0 min-w-0 flex-1 flex-col">
        <header className="flex shrink-0 items-center justify-between gap-4 border-b border-base-300/55 px-6 py-3.5">
          <div className="min-w-0">
            <h2 className="wp-shiny-text block max-w-full truncate text-[16px] font-semibold text-base-content">
              {activeMeta?.label}
            </h2>
            <p className="mt-0.5 truncate text-xs text-base-content/68">
              {activeMeta?.subtitle}
            </p>
          </div>
          <div className="flex shrink-0 items-center gap-2">
            {headerExtra}
            <button
              type="button"
              className="btn btn-ghost btn-sm h-8 w-8 min-w-0 shrink-0 rounded-full px-0"
              aria-label={closeAriaLabel}
              onClick={onClose}
            >
              <X size={16} weight="bold" />
            </button>
          </div>
        </header>

        {topBanner}

        <div className={`wp-subtle-scroll flex min-h-0 flex-1 flex-col overflow-y-auto ${bodyClassName}`}>
          <AnimatePresence mode="wait" initial={false}>
            <motion.div
              key={activeSection}
              className="flex flex-col"
              initial={reduceMotion ? { opacity: 0 } : { opacity: 0, y: 6 }}
              animate={{ opacity: 1, y: 0 }}
              exit={reduceMotion ? { opacity: 0 } : { opacity: 0, y: -4 }}
              transition={
                reduceMotion
                  ? { duration: 0.08 }
                  : {
                      opacity: { duration: 0.15, ease: arcMotion.ease.enter },
                      y: { duration: 0.2, ease: arcMotion.ease.enter },
                    }
              }
            >
              {children}
            </motion.div>
          </AnimatePresence>
        </div>

        {footer}
      </div>
    </ModalShell>
  )
}
