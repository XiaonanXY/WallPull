import { useEffect, useRef } from 'react'
import {
  Check,
  CheckCheck,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  CircleCheck,
  CircleX,
  Compass,
  Copy,
  Cpu,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  Film,
  Folder,
  FolderOpen,
  Globe,
  Heart,
  Image,
  Info,
  Layers,
  Link2,
  Menu,
  MessageCircle,
  Monitor,
  Moon,
  Music,
  Palette,
  Pause,
  Play,
  RefreshCw,
  Settings,
  ShieldCheck,
  SlidersHorizontal,
  Smartphone,
  SquarePen,
  Sun,
  Tablet,
  Toolbox,
  Trash2,
  TriangleAlert,
  Upload,
  Video,
} from 'lucide-react-motion'

const ICON_MAP = {
  upload: Upload,
  toolbox: Toolbox,
  sun: Sun,
  moon: Moon,
  settings: Settings,
  refresh: RefreshCw,
  filter: SlidersHorizontal,
  folder: Folder,
  folderOpen: FolderOpen,
  palette: Palette,
  tablet: Tablet,
  cpu: Cpu,
  eye: Eye,
  eyeClosed: EyeOff,
  info: Info,
  copy: Copy,
  checkCircle: CircleCheck,
  heart: Heart,
  monitor: Monitor,
  download: Download,
  layers: Layers,
  video: Video,
  edit: SquarePen,
  trash: Trash2,
  compass: Compass,
  arrowLeft: ChevronLeft,
  arrowRight: ChevronRight,
  arrowDown: ChevronDown,
  menu: Menu,
  link: Link2,
  phone: Smartphone,
  check: CheckCheck,
  checkSingle: Check,
  closeCircle: CircleX,
  warning: TriangleAlert,
  external: ExternalLink,
  globe: Globe,
  play: Play,
  pause: Pause,
  music: Music,
  shield: ShieldCheck,
  gallery: Image,
  videoFrame: Film,
  message: MessageCircle,
}

const INTERACTIVE_HOST = 'button, a, [role="menuitem"], [role="option"], [role="tab"], [data-motion-icon-group]'

/**
 * Unified animated Lucide icon wrapper powered by lucide-react-motion (MIT).
 * Uses each icon's hand-designed signature physics animation triggered automatically
 * when hovering its nearest interactive host (zero idle CPU, respects reduced motion).
 */
export default function AppIcon({
  name,
  size = 16,
  className = '',
  style,
  strokeWidth = 1.85,
  animated = true,
}) {
  const iconRef = useRef(null)
  const Comp = ICON_MAP[name]

  useEffect(() => {
    if (!animated || !Comp) return undefined
    const node = iconRef.current?.node
    if (!node) return undefined
    const host = node.closest(INTERACTIVE_HOST) || node
    const onEnter = () => {
      if (host instanceof HTMLButtonElement && host.disabled) return
      iconRef.current?.play?.()
    }
    const onLeave = () => {
      iconRef.current?.reset?.()
    }
    host.addEventListener('pointerenter', onEnter)
    host.addEventListener('pointerleave', onLeave)
    return () => {
      host.removeEventListener('pointerenter', onEnter)
      host.removeEventListener('pointerleave', onLeave)
    }
  }, [Comp, animated])

  if (!Comp) return null
  return (
    <Comp
      ref={iconRef}
      size={size}
      className={className}
      style={style}
      strokeWidth={strokeWidth}
      trigger="manual"
      mode="signature"
      aria-hidden="true"
    />
  )
}
