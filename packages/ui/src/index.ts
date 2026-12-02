"use client"

export { cn } from "./lib/utils"
export { ThemeProvider, useTheme } from "./components/theme-provider"

// The shadcn UI components
export { Badge } from "./components/ui/badge"
export { Button } from "./components/ui/button"
export {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "./components/ui/dialog"
export { Input } from "./components/ui/input"
export { Label } from "./components/ui/label"
export { ShineBorder } from "./components/ui/shine-border"
export { Tabs, TabsContent, TabsList, TabsTrigger } from "./components/ui/tabs"
export { ToggleGroup, ToggleGroupItem } from "./components/ui/toggle-group"
export {
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from "./components/ui/empty"

// Icon surface for workspace consumers (lucide-react is a dep of this
// package, so apps import glyphs through the barrel instead of relying
// on undeclared/hoisted node_modules).
export {
  AppWindowIcon,
  ArrowLeftIcon,
  BrainIcon,
  CameraIcon,
  CaptionsIcon,
  CheckIcon,
  ChevronDownIcon,
  ChevronRightIcon,
  ChevronUpIcon,
  CopyIcon,
  EllipsisIcon,
  FastForwardIcon,
  GripVerticalIcon,
  HistoryIcon,
  ImagesIcon,
  InfoIcon,
  KeyboardIcon,
  KeyRoundIcon,
  LayoutGridIcon,
  LockIcon,
  MessageSquareTextIcon,
  MicIcon,
  MicAudioLinesIcon,
  MonitorDotIcon,
  MonitorIcon,
  MoonIcon,
  PanelTopIcon,
  PauseIcon,
  PencilIcon,
  PlayIcon,
  RefreshCwIcon,
  RewindIcon,
  RotateCcwClockIcon,
  RotateCcwIcon,
  RotateCwIcon,
  SettingsIcon,
  ShareIcon,
  ShieldIcon,
  ShieldAlertIcon,
  ShieldCheckIcon,
  SlidersHorizontalIcon,
  SquareIcon,
  SunIcon,
  TimerIcon,
  Trash2Icon,
  VideoIcon,
  WandSparklesIcon,
  WrenchIcon,
  XIcon,
  type LucideIcon,
} from "lucide-react"
