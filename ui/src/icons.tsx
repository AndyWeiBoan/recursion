import { memo } from "react";
// Every icon in the app, from one set (Lucide, ISC licence, lucide.dev) with one stroke, so they
// read as one family. Use them by name; Claude's and Codex's own marks are not icons and stay
// as they are (see KIND in WorkspaceView).
import {
  createLucideIcon,
  Languages,
  ThumbsUp,
  ThumbsDown,
  Clock,
  Pin,
  Flag,
  BookOpenText,
  Pause,
  Play,
  Library,
  Brain,
  Database,
  Server,
  NotebookPen,
  SlidersHorizontal,
  Tag,
  FolderInput,
  FolderPlus,
  Lock,
  VolumeX,
  Volume2,
  Link,
  GitCompare,
  Pencil,
  BadgeCheck,
  ChevronUp,
  Archive,
  ArchiveRestore,
  ArrowDown,
  ArrowLeft,
  ArrowUp,
  Bold,
  ChartColumn,
  Check,
  ChevronDown,
  ClipboardList,
  ListChecks,
  ChevronRight,
  ChevronLeft,
  Code,
  Columns2,
  Copy,
  CornerDownRight,
  CornerUpLeft,
  Ellipsis,
  ExternalLink,
  Eye,
  File,
  FilePen,
  Gauge,
  FileText,
  Folder,
  Globe,
  GripVertical,
  Hand,
  House,
  History,
  ScrollText,
  Image,
  Info,
  Italic,
  KeyRound,
  Keyboard,
  Layers,
  List,
  ListOrdered,
  LoaderCircle,
  LocateFixed,
  MessageSquare,
  MessagesSquare,
  Minus,
  Moon,
  NotebookText,
  PanelLeft,
  Paperclip,
  Plug,
  Plus,
  Reply,
  RotateCcw,
  RotateCw,
  Rows2,
  Search,
  Settings,
  Sparkles,
  Trash2,
  Square,
  SquareCheck,
  GitFork,
  Monitor,
  Download,
  CircleCheck,
  CircleDashed,
  CircleMinus,
  CircleX,
  ListTodo,
  SquareSlash,
  Maximize2,
  Mic,
  Minimize2,
  WandSparkles,
  SquareCode,
  SquareTerminal,
  Strikethrough,
  Sun,
  TriangleAlert,
  User,
  Users,
  Workflow,
  X,
  Zap,
  type LucideIcon,
} from "lucide-react";
import { useEffect, useRef } from "react";

// An A with a pen at its foot (formatting), drawn in Lucide's grid and stroke.
const APen = createLucideIcon("APen", [
  ["path", { d: "m3 19 6-15 6 15", key: "a" }],
  ["path", { d: "M5.4 13h7.2", key: "b" }],
  ["path", { d: "M21.4 12.6a1.4 1.4 0 0 0-2-2L14 16v2h2z", key: "c" }],
]);

const ICONS = {
  // the chat box toolbar
  bold: Bold,
  format: APen,
  italic: Italic,
  strike: Strikethrough,
  code: Code,
  codeBlock: SquareCode,
  bullets: List,
  numbers: ListOrdered,
  poll: ChartColumn,
  attach: Paperclip,
  mic: Mic,
  // things
  folder: Folder,
  folderAdd: FolderPlus,
  file: File,
  doc: FileText,
  diagram: Workflow,
  page: Globe,
  todo: SquareCheck,
  workflow: GitFork,
  // Settings › General › appearance
  themeSystem: Monitor,
  // a preview's "save as"
  download: Download,
  // a task's state, and a todo list (beside `workflow`)
  taskDone: CircleCheck,
  taskTodo: CircleDashed,
  taskFailed: CircleX,
  taskIgnored: CircleMinus,
  todoList: ListTodo,
  asks: SquareSlash,
  skill: WandSparkles,
  // the 產出 drawer: its chat alone in the window, or beside its splits again
  zoomIn: Maximize2,
  zoomOut: Minimize2,
  thread: MessageSquare,
  image: Image,
  note: NotebookText,
  outputs: Layers,
  // panels
  terminal: SquareTerminal,
  chat: MessagesSquare,
  browser: Globe,
  // Home, and its pages
  home: House,
  welcome: Sparkles,
  sidebar: PanelLeft,
  splitRight: Columns2,
  splitDown: Rows2,
  // actions
  close: X,
  add: Plus,
  minus: Minus,
  more: Ellipsis,
  grip: GripVertical,
  copy: Copy,
  thumbUp: ThumbsUp,
  thumbDown: ThumbsDown,
  check: Check,
  reload: RotateCw,
  rewind: RotateCcw,
  reply: Reply,
  bring: CornerUpLeft,
  quote: CornerDownRight,
  translate: Languages,
  result: CornerDownRight,
  open: ExternalLink,
  find: LocateFixed,
  search: Search,
  preview: Eye,
  // a recap card's tools
  archive: Archive,
  unarchive: ArchiveRestore,
  trash: Trash2,
  summarize: Sparkles,
  back: ArrowLeft,
  up: ArrowUp,
  down: ArrowDown,
  stop: Square,
  expand: ChevronRight,
  prev: ChevronLeft,
  next: ChevronRight,
  dropdown: ChevronDown,
  recent: History,
  recap: ScrollText,
  // state
  busy: LoaderCircle,
  key: KeyRound,
  warn: TriangleAlert,
  light: Sun,
  dark: Moon,
  // what an agent may do without asking (PermMode)
  ask: Hand,
  edits: FilePen,
  auto: Zap,
  clock: Clock,
  play: Play,
  pause: Pause,
  // settings
  agents: Users,
  usage: Gauge,
  settings: Settings,
  user: User,
  plug: Plug,
  keyboard: Keyboard,
  info: Info,
  knowledge: Library,
  memory: Brain,
  source: Database,
  conn: Server,
  noteKind: NotebookPen,
  custom: SlidersHorizontal,
  tag: Tag,
  move: FolderInput,
  lock: Lock,
  pin: Pin,
  summary: ListChecks,
  taskCard: ClipboardList,
  flag: Flag,
  wiki: BookOpenText,
  muted: VolumeX,
  unmuted: Volume2,
  link: Link,
  compare: GitCompare,
  edit: Pencil,
  verified: BadgeCheck,
  sortUp: ChevronUp,
} satisfies Record<string, LucideIcon>;

export type IconName = keyof typeof ICONS;

/** `busy` spins (the `.spin` of the old ✳). A size in px, or "1em" to follow the text it sits in. */
export const Icon = memo(function Icon({ name, size = 16, className }: { name: IconName; size?: number | string; className?: string }) {
  const C = ICONS[name];
  // A name this build doesn't know (a view newer than its icons, mid-reload) draws nothing rather than taking the view down.
  if (!C) return null;
  return <C size={size} strokeWidth={2} aria-hidden="true" className={`ic${name === "busy" ? " spin" : ""}${className ? ` ${className}` : ""}`} />;
});

/** The agents' makers' marks as round badges: Claude's, and OpenAI's for Codex (paths from Lobe
 * Icons, MIT, lobehub.com/icons; colours from the badges the human picked). The mark is its own
 * layer of its own. */
const BRANDS = {
  claude: { bg: "#D77655", fg: "#FCF2EE", scale: 0.72, d: "M4.709 15.955l4.72-2.647.08-.23-.08-.128H9.2l-.79-.048-2.698-.073-2.339-.097-2.266-.122-.571-.121L0 11.784l.055-.352.48-.321.686.06 1.52.103 2.278.158 1.652.097 2.449.255h.389l.055-.157-.134-.098-.103-.097-2.358-1.596-2.552-1.688-1.336-.972-.724-.491-.364-.462-.158-1.008.656-.722.881.06.225.061.893.686 1.908 1.476 2.491 1.833.365.304.145-.103.019-.073-.164-.274-1.355-2.446-1.446-2.49-.644-1.032-.17-.619a2.97 2.97 0 01-.104-.729L6.283.134 6.696 0l.996.134.42.364.62 1.414 1.002 2.229 1.555 3.03.456.898.243.832.091.255h.158V9.01l.128-1.706.237-2.095.23-2.695.08-.76.376-.91.747-.492.584.28.48.685-.067.444-.286 1.851-.559 2.903-.364 1.942h.212l.243-.242.985-1.306 1.652-2.064.73-.82.85-.904.547-.431h1.033l.76 1.129-.34 1.166-1.064 1.347-.881 1.142-1.264 1.7-.79 1.36.073.11.188-.02 2.856-.606 1.543-.28 1.841-.315.833.388.091.395-.328.807-1.969.486-2.309.462-3.439.813-.042.03.049.061 1.549.146.662.036h1.622l3.02.225.79.522.474.638-.079.485-1.215.62-1.64-.389-3.829-.91-1.312-.329h-.182v.11l1.093 1.068 2.006 1.81 2.509 2.33.127.578-.322.455-.34-.049-2.205-1.657-.851-.747-1.926-1.62h-.128v.17l.444.649 2.345 3.521.122 1.08-.17.353-.608.213-.668-.122-1.374-1.925-1.415-2.167-1.143-1.943-.14.08-.674 7.254-.316.37-.729.28-.607-.461-.322-.747.322-1.476.389-1.924.315-1.53.286-1.9.17-.632-.012-.042-.14.018-1.434 1.967-2.18 2.945-1.726 1.845-.414.164-.717-.37.067-.662.401-.589 2.388-3.036 1.44-1.882.93-1.086-.006-.158h-.055L4.132 18.56l-1.13.146-.487-.456.061-.746.231-.243 1.908-1.312-.006.006z" },
  // Codex is ink on paper either way: light on dark, dark on light (styles.css --codex-*).
  codex: { bg: "var(--codex-bg)", fg: "var(--codex-fg)", scale: 0.63, d: "M9.205 8.658v-2.26c0-.19.072-.333.238-.428l4.543-2.616c.619-.357 1.356-.523 2.117-.523 2.854 0 4.662 2.212 4.662 4.566 0 .167 0 .357-.024.547l-4.71-2.759a.797.797 0 00-.856 0l-5.97 3.473zm10.609 8.8V12.06c0-.333-.143-.57-.429-.737l-5.97-3.473 1.95-1.118a.433.433 0 01.476 0l4.543 2.617c1.309.76 2.189 2.378 2.189 3.948 0 1.808-1.07 3.473-2.76 4.163zM7.802 12.703l-1.95-1.142c-.167-.095-.239-.238-.239-.428V5.899c0-2.545 1.95-4.472 4.591-4.472 1 0 1.927.333 2.712.928L8.23 5.067c-.285.166-.428.404-.428.737v6.898zM12 15.128l-2.795-1.57v-3.33L12 8.658l2.795 1.57v3.33L12 15.128zm1.796 7.23c-1 0-1.927-.332-2.712-.927l4.686-2.712c.285-.166.428-.404.428-.737v-6.898l1.974 1.142c.167.095.238.238.238.428v5.233c0 2.545-1.974 4.472-4.614 4.472zm-5.637-5.303l-4.544-2.617c-1.308-.761-2.188-2.378-2.188-3.948A4.482 4.482 0 014.21 6.327v5.423c0 .333.143.571.428.738l5.947 3.449-1.95 1.118a.432.432 0 01-.476 0zm-.262 3.9c-2.688 0-4.662-2.021-4.662-4.519 0-.19.024-.38.047-.57l4.686 2.71c.286.167.571.167.856 0l5.97-3.448v2.26c0 .19-.07.333-.237.428l-4.543 2.616c-.619.357-1.356.523-2.117.523zm5.899 2.83a5.947 5.947 0 005.827-4.756C22.287 18.339 24 15.84 24 13.296c0-1.665-.713-3.282-1.998-4.448.119-.5.19-.999.19-1.498 0-3.401-2.759-5.947-5.946-5.947-.642 0-1.26.095-1.88.31A5.962 5.962 0 0010.205 0a5.947 5.947 0 00-5.827 4.757C1.713 5.447 0 7.945 0 10.49c0 1.666.713 3.283 1.998 4.448-.119.5-.19 1-.19 1.499 0 3.401 2.759 5.946 5.946 5.946.642 0 1.26-.095 1.88-.309a5.96 5.96 0 004.162 1.713z" },
  // Any agent over the Agent Client Protocol (the built-in one, OpenCode…): a plain cube.
  acp: { bg: "#3A6EA5", fg: "#F2F6FB", scale: 0.66, d: "M12 1.5l9.5 5.25v10.5L12 22.5l-9.5-5.25V6.75L12 1.5zm0 2.6L5.6 7.65 12 11.2l6.4-3.55L12 4.1zM4.75 9.55v6.4l6.1 3.38v-6.4l-6.1-3.38zm14.5 0l-6.1 3.38v6.4l6.1-3.38v-6.4z" },
};

// One observer for every working badge: the sidebar's blink runs only while the badge is on screen
// (inside its scrolling list, and the list in view), so a long list costs only what shows.
const seen = typeof IntersectionObserver === "undefined" ? null : new IntersectionObserver((entries) => {
  for (const e of entries) (e.target as HTMLElement).classList.toggle("on-screen", e.isIntersecting);
});

export function BrandMark({ kind, size = 16, running = false, className }: { kind: keyof typeof BRANDS; size?: number; running?: boolean; className?: string }) {
  const b = BRANDS[kind];
  const ref = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const el = ref.current;
    if (!running || !el || !seen) return;
    seen.observe(el);
    return () => (seen.unobserve(el), el.classList.remove("on-screen"));
  }, [running]);
  // The round is the span's background, the mark an element of its own. While it works, a ring
  // in the accent colour stands around the badge, still; in the sidebar it blinks (.brand in
  // styles.css).
  return (
    <span ref={ref} aria-hidden="true" className={`ic brand${running ? " run" : ""}${className ? ` ${className}` : ""}`} style={{ width: size, height: size, background: b.bg }}>
      <svg className={`brand-mark brand-${kind}`} viewBox="0 0 24 24" width={size * b.scale} height={size * b.scale}>
        <path style={{ fill: b.fg }} fillRule="evenodd" d={b.d} />
      </svg>
    </span>
  );
}
