// Local English / Spanish switch. The interface is written in English; when Spanish is on, visible words,
// placeholders and labels are swapped on the page. Choice is kept on this device only.
import { emit, state } from "./state";
import { lsGet, lsSet } from "./dom";

export type Lang = "en" | "es";
let lang: Lang = lsGet<Lang>("vc.lang", "en") === "es" ? "es" : "en";
export const getLang = (): Lang => lang;

const ES: Record<string, string> = {
  // window + sidebar
  "Toggle sidebar": "Mostrar u ocultar barra lateral", "Search and commands (Ctrl+K)": "Buscar y comandos (Ctrl+K)", "Search and commands": "Buscar y comandos",
  "Toggle right panel (Ctrl+.)": "Mostrar u ocultar panel derecho (Ctrl+.)", "Toggle right panel": "Mostrar u ocultar panel derecho", "Navigation": "Navegación",
  "New Chat": "Nuevo chat", "Schedules": "Programaciones", "Extensions": "Extensiones", "MCPs": "MCPs", "Plugins": "Plugins", "Skills": "Habilidades", "Rules": "Reglas",
  "Pinned": "Fijados", "Projects": "Proyectos", "Projects · archived": "Proyectos · archivados", "Conversations": "Conversaciones", "Settings": "Ajustes",
  "Pin a chat to keep it here.": "Fija un chat para tenerlo aquí.", "Chats without a project show up here.": "Los chats sin proyecto aparecen aquí.",
  "No projects yet. Use + to add a folder.": "Aún no hay proyectos. Usa + para añadir una carpeta.", "No chats here yet.": "Aún no hay chats aquí.", "No chats yet.": "Aún no hay chats.",
  "No chats yet. Start one with New Chat.": "Aún no hay chats. Empieza uno con Nuevo chat.",
  "Group by": "Agrupar por", "Sort by": "Ordenar por", "Filters": "Filtros", "Display": "Mostrar", "Auto-pinning": "Fijado automático", "Project": "Proyecto", "Repo": "Repositorio", "Environment": "Entorno", "Status": "Estado", "None": "Ninguno",
  "Last updated": "Última actualización", "Last prompt": "Último mensaje", "Manual": "Manual", "Active": "Activo", "Needs OK": "Necesita OK", "Idle": "Inactivo", "Archived only": "Solo archivados", "Card subtitles": "Subtítulos de tarjeta",
  "Pin chats that need OK": "Fijar chats que necesitan OK", "Pin chats that are running": "Fijar chats en ejecución", "Add a project folder": "Añadir carpeta de proyecto",
  "Group, sort, archive and display options": "Opciones de agrupar, ordenar y archivar", "Group, sort and filter options": "Opciones de agrupar, ordenar y filtrar", "New conversation": "Nueva conversación",
  // launch + composer
  "What should we build today?": "¿Qué construimos hoy?", "Everything runs on your computer. No cloud account needed.": "Todo se ejecuta en tu computadora. No necesitas cuenta en la nube.",
  "Ask anything, @ to mention, / for actions": "Pregunta lo que sea, @ para mencionar, / para acciones", "This Computer (Local)": "Esta computadora (local)", "No project": "Sin proyecto",
  "Quick": "Quick", "VectoFlow": "VectoFlow", "VectoHive": "VectoHive",
  "One pass in your folder. No plan, no helpers.": "Una sola pasada en tu carpeta. Sin plan ni ayudantes.", "A planner reads first, then a builder makes the change.": "Un planificador lee primero y luego un constructor hace el cambio.",
  "A team of helpers shares one board, each in its own safe copy.": "Un equipo de ayudantes comparte un tablero, cada uno en su propia copia segura.",
  "One pass. No plan, no helpers.": "Una pasada. Sin plan ni ayudantes.", "Plans first, then builds.": "Primero planifica, luego construye.", "A team of helpers on one shared board.": "Un equipo de ayudantes en un tablero compartido.",
  "Guarded": "Protegido", "Balanced": "Equilibrado", "Full Auto": "Automático total", "Plan": "Plan", "Asks before every edit or command": "Pregunta antes de cada edición o comando",
  "Edits freely, asks before risky steps": "Edita con libertad, pregunta antes de pasos riesgosos", "Runs on its own inside the sandbox": "Funciona solo dentro del entorno aislado", "Read-only. Writes a plan for you to review": "Solo lectura. Escribe un plan para que lo revises",
  "Model": "Modelo", "Effort": "Esfuerzo", "Message": "Mensaje", "Send": "Enviar", "Attach or insert": "Adjuntar o insertar", "Voice input": "Entrada de voz", "Context window": "Ventana de contexto", "Choose gear": "Elegir velocidad",
  "Choose project": "Elegir proyecto", "Choose worktree": "Elegir copia de trabajo", "Choose model and effort": "Elegir modelo y esfuerzo", "Choose safety Shield": "Elegir escudo de seguridad", "Choose a gear": "Elegir una velocidad",
  "@ Mention a file or helper": "@ Mencionar un archivo o ayudante", "/ Slash commands": "/ Comandos con barra", "! Run a shell command": "! Ejecutar un comando de shell", "+ Add project folder": "+ Añadir carpeta de proyecto",
  "+ Try a change (new safe copy)": "+ Probar un cambio (nueva copia segura)", "main folder": "carpeta principal", "safe copy": "copia segura", "No projects yet.": "Aún no hay proyectos.",
  "! Shell · runs in your work folder": "! Shell · se ejecuta en tu carpeta de trabajo", "Send as a steering note": "Enviar como nota de dirección",
  // thread
  "Pin this chat": "Fijar este chat", "Unpin this chat": "Desfijar este chat", "Rename": "Renombrar", "Archive this chat": "Archivar este chat", "Restore this chat": "Restaurar este chat", "Working...": "Trabajando...",
  "Review checkpoint": "Punto de revisión", "Approve": "Aprobar", "Request Changes": "Pedir cambios", "Reject": "Rechazar", "See what changed": "Ver qué cambió", "Review notes sent": "Notas de revisión enviadas",
  // right panel
  "Work": "Trabajo", "Files": "Archivos", "Changes": "Cambios", "Context": "Contexto", "Outputs": "Salidas", "Workbench": "Mesa de trabajo", "Ready to Ship": "Listo para enviar",
  "Nothing is waiting on you.": "Nada está esperando por ti.", "No helpers are working right now.": "Ningún ayudante está trabajando ahora.", "Nothing is ready to ship yet.": "Aún no hay nada listo para enviar.",
  "Approve & ship": "Aprobar y enviar", "Folder leases": "Carpetas asignadas", "Heavy builds": "Compilaciones pesadas", "Team board": "Tablero del equipo", "Post": "Publicar", "Post to the team": "Publicar al equipo",
  "Helpers post short updates here.": "Los ayudantes publican aquí actualizaciones cortas.", "Add a project folder to browse its files.": "Añade una carpeta de proyecto para ver sus archivos.",
  "Pick a file to read it here. Files open read-only. Select text to comment on it.": "Elige un archivo para leerlo aquí. Se abre en solo lectura. Selecciona texto para comentar.", "Comment": "Comentar",
  "Git, in plain English": "Git, en lenguaje sencillo", "Plain": "Sencillo", "Under the hood": "Bajo el capó", "Try a change": "Probar un cambio", "Save a checkpoint": "Guardar un punto de control", "Send live": "Publicar",
  "Undo safely": "Deshacer con seguridad", "Run setup script": "Ejecutar script de preparación", "Stage Hunk": "Preparar bloque", "Revert Hunk": "Revertir bloque", "No changes yet in this folder.": "Aún no hay cambios en esta carpeta.",
  "Context window ": "Ventana de contexto ", "Auto-Compact": "Auto-compactar", "Compact Now": "Compactar ahora", "Loaded rules": "Reglas cargadas", "Folder environment": "Entorno de la carpeta", "Shield rules": "Reglas del escudo",
  "Always ask": "Preguntar siempre", "Allowed": "Permitido", "Blocked": "Bloqueado", "Memory": "Memoria", "Tools": "Herramientas", "Chat": "Chat",
  "Artifacts": "Artefactos", "+ New Preview": "+ Nueva vista previa", "Ready to review": "Listo para revisar", "Approved": "Aprobado", "Changes requested": "Cambios pedidos", "Rejected": "Rechazado", "All": "Todo", "Preview": "Vista previa",
  "Desktop": "Escritorio", "Phone": "Teléfono", "Drop Pin": "Soltar pin", "Pinning": "Colocando pin", "Open": "Abrir", "Isolated browser": "Navegador aislado", "Pick an artifact, or open a local web page below.": "Elige un artefacto o abre una página web local abajo.",
  "Terminal": "Terminal", "Save draft": "Guardar borrador", "Remove": "Quitar", "Cancel": "Cancelar", "Close": "Cerrar", "Quote in chat": "Citar en el chat", "Add to batch": "Añadir al lote", "Clear": "Limpiar",
  "Add a note, or leave it empty": "Añade una nota, o déjalo vacío", "Your note": "Tu nota", "Dictate a note": "Dictar una nota", "Dictate": "Dictar", "What should change here?": "¿Qué debería cambiar aquí?",
  "Specs, docs, diagrams and pages that your helpers make show up here for your OK.": "Las especificaciones, documentos, diagramas y páginas que hagan tus ayudantes aparecen aquí para tu OK.", "Nothing in this filter.": "Nada en este filtro.",
  // views
  "Every setting saves as you change it. Project and Local scopes override Global.": "Cada ajuste se guarda al cambiarlo. Proyecto y Local reemplazan a Global.", "Global": "Global", "Local": "Local",
  "General": "General", "Shield & permissions": "Escudo y permisos", "Browser": "Navegador", "Environment variables": "Variables de entorno", "Safe copies & setup": "Copias seguras y preparación", "Hooks": "Ganchos",
  "Auto-Compact & memory": "Auto-compactar y memoria", "Git": "Git", "Workspace": "Espacio de trabajo", "Appearance & background": "Apariencia y segundo plano", "Providers & quota": "Proveedores y cuota", "CLI inheritance": "Herencia de CLI",
  "Secrets vault": "Bóveda de secretos", "Parity status": "Estado de paridad", "Default model and how hard it thinks.": "Modelo por defecto y cuánto razona.", "Always allow": "Permitir siempre", "Always block": "Bloquear siempre",
  "Permission rules": "Reglas de permisos", "Sandbox": "Entorno aislado", "Extra writable folders": "Carpetas extra con escritura", "Allowed network domains": "Dominios de red permitidos", "Files outside the project": "Archivos fuera del proyecto", "Internet access": "Acceso a internet",
  "Browser allowlist": "Lista permitida del navegador", "Downloads folder": "Carpeta de descargas", "Link handling": "Manejo de enlaces", "Save browser history": "Guardar historial del navegador", "Shield mode": "Modo del escudo",
  "Disable all hooks": "Desactivar todos los ganchos", "Compact at (% of window)": "Compactar al (% de la ventana)", "Compact at (tokens, overrides %)": "Compactar en (tokens, reemplaza %)", "Credit VectoCode in commits": "Acreditar a VectoCode en los commits",
  "Commit trailer": "Pie del commit", "Pull request footer": "Pie del pull request", "Respect .gitignore": "Respetar .gitignore", "Auto memory": "Memoria automática", "Include Git instructions": "Incluir instrucciones de Git",
  "Clean up old data after (days)": "Limpiar datos antiguos después de (días)", "Workspace density": "Densidad del espacio", "Keep this computer awake": "Mantener la computadora despierta", "Keep running in the background": "Seguir en segundo plano",
  "Notifications": "Notificaciones", "Status line": "Línea de estado", "Schedule time zone": "Zona horaria de programaciones", "Heavy builds at once": "Compilaciones pesadas a la vez", "Use Claude CLI tools": "Usar herramientas de Claude CLI",
  "Use Antigravity CLI tools": "Usar herramientas de Antigravity CLI", "Use Codex CLI tools": "Usar herramientas de Codex CLI", "Strict MCP config": "Configuración MCP estricta", "Seal in keychain": "Guardar en el llavero", "Check masking": "Probar enmascarado", "Check": "Probar",
  "Live plan usage": "Uso del plan en vivo", "Optional offline AI (this computer)": "IA sin conexión opcional (en esta computadora)", "Computer memory & speed": "Memoria y velocidad de la computadora", "Check for Ollama": "Buscar Ollama", "Local models": "Modelos locales", "Find local models": "Buscar modelos locales", "Run health check": "Ejecutar chequeo de salud", "Health check": "Chequeo de salud", "Language": "Idioma",
  "Project and Local scopes unlock once you add a project folder. Until then everything saves to Global.": "Los ámbitos Proyecto y Local se activan al añadir una carpeta de proyecto. Mientras tanto todo se guarda en Global.",
  "Connect tools in two layers: what you already use, and what VectoCode manages.": "Conecta herramientas en dos capas: lo que ya usas y lo que gestiona VectoCode.", "Save memory": "Guardar memoria", "Shared project memory": "Memoria compartida del proyecto",
  "Background tasks that run on a timer, each in its own safe copy. New schedules start paused.": "Tareas en segundo plano con temporizador, cada una en su copia segura. Las nuevas programaciones empiezan en pausa.",
  "New schedule": "Nueva programación", "Close form": "Cerrar formulario", "Create (paused)": "Crear (en pausa)", "Scheduled tasks": "Tareas programadas", "Start loop": "Iniciar bucle", "No schedules yet.": "Aún no hay programaciones.",
  "Loops (while this window is open)": "Bucles (mientras esta ventana está abierta)", "paused": "en pausa", "running": "en marcha", "started": "iniciado",
  // modals
  "Keyboard shortcuts": "Atajos de teclado", "Send message": "Enviar mensaje", "New line": "Nueva línea", "Command palette": "Paleta de comandos", "Cycle safety Shield": "Cambiar escudo de seguridad", "Slash commands": "Comandos con barra",
  "Run a shell command in the work folder": "Ejecutar un comando de shell en la carpeta de trabajo", "Mention a file, helper or rule": "Mencionar un archivo, ayudante o regla", "Show this list (empty prompt)": "Mostrar esta lista (mensaje vacío)",
  "Close any popup": "Cerrar cualquier ventana", "Toggle the right panel": "Mostrar u ocultar el panel derecho", "Add project": "Añadir proyecto", "New preview": "Nueva vista previa", "Create preview": "Crear vista previa",
  "Web page": "Página web", "Document": "Documento", "Image": "Imagen", "Local address": "Dirección local", "Search commands, chats and panels": "Buscar comandos, chats y paneles", "Nothing matches.": "Nada coincide.",
  "Work folder": "Carpeta de trabajo", "engine on": "motor activo", "engine off": "motor apagado", "demo data": "datos de ejemplo",
  // voice
  "Live voice": "Voz en vivo", "Start Voice": "Iniciar voz", "Stop Voice": "Detener voz", "Interrupt": "Interrumpir", "Hands-free": "Manos libres", "Push to speak": "Pulsar para hablar", "Hold to talk": "Mantén para hablar", "Listening...": "Escuchando...",
  "Mute replies": "Silenciar respuestas", "Replies muted": "Respuestas en silencio", "Read it out loud": "Leerlo en voz alta", "Refresh": "Actualizar", "Listening": "Escuchando", "Thinking": "Pensando", "Speaking": "Hablando", "Interrupted": "Interrumpido",
  "Voice is off. Start it to talk across all your projects.": "La voz está apagada. Inícialo para hablar con todos tus proyectos.", "Listening. Say what you need.": "Escuchando. Di lo que necesitas.", "Type a request below.": "Escribe una petición abajo.",
  "Ask for status, or tell it what to do": "Pide un estado, o dile qué hacer", "Tell the coordinator": "Díselo al coordinador", "Voice settings": "Ajustes de voz", "Close voice": "Cerrar voz", "Listening mode": "Modo de escucha",
  "Needs your OK": "Necesita tu OK", "Sent to chat": "Enviado al chat", "Readout": "Resumen", "Open Needs OK": "Abrir Necesita OK", "Open chat": "Abrir chat", "Voice provider": "Proveedor de voz", "Speaking speed": "Velocidad de voz", "Voice": "Voz",
  "Hands-free duplex": "Dúplex manos libres", "Open voice": "Abrir voz", "Voice dock": "Barra de voz", "Open Secrets vault": "Abrir bóveda de secretos", "Local Whisper address": "Dirección de Whisper local", "Local Piper address": "Dirección de Piper local",
  "Extract Keyframes": "Extraer fotogramas", "Attach to chat": "Adjuntar al chat", "No size limit": "Sin límite de tamaño", "Dictate into message": "Dictar en el mensaje",
  "Open in Outputs": "Abrir en Salidas", "Close large view": "Cerrar vista grande", "Open large view": "Abrir vista grande", "Bring it back": "Traerlo de vuelta",
  // phase 4
  "Phone Companion": "Compañero móvil", "Pair a Phone": "Vincular un teléfono", "Revoke Access": "Revocar acceso", "Browse folder": "Examinar carpeta", "Runtime": "Entorno de ejecución", "Native Desktop": "Escritorio nativo", "Local Web Server": "Servidor web local",
  "Connect this phone": "Conectar este teléfono", "Connect": "Conectar", "Disconnect": "Desconectar", "Connected": "Conectado", "Active chats": "Chats activos", "Steer the coordinator": "Dirigir al coordinador", "Pairing code or token": "Código de vinculación o token",
  "Chat to steer": "Chat a dirigir", "Steering note": "Nota de dirección", "Copy token": "Copiar token", "Copy link": "Copiar enlace", "Open preview": "Abrir vista previa", "Review": "Revisar",
  "No chats are open on your computer.": "No hay chats abiertos en tu computadora.", "Companion link": "Enlace del compañero", "Pairing token": "Token de vinculación",
  // phase 5
  "Mute Agent": "Silenciar agente", "Unmute Agent": "Activar voz", "Mute Mic": "Silenciar mic", "Unmute Mic": "Activar mic",
  "Mute AI": "Silenciar IA", "Unmute AI": "Activar IA", "Voice Speed": "Velocidad de voz", "Voice transcript": "Transcripción de voz", "Status & tools": "Estado y herramientas",
  "Launch VectoHive Run": "Lanzar equipo VectoHive", "Launch VectoHive": "Lanzar VectoHive", "Goal for the team...": "Objetivo para el equipo...",
  "Stop": "Detener", "Browser Fallback": "Respaldo del navegador", "$0 Local Whisper+Piper": "$0 Whisper+Piper local",
  // wave 1
  "Connectors": "Conectores", "GitHub": "GitHub", "Search settings": "Buscar ajustes", "Refresh usage": "Actualizar uso",
  "Logins & Passwords": "Inicios y contraseñas", "API Keys & Tokens": "Claves API y tokens",
  "Vault & passwords": "Bóveda y contraseñas", "Core": "Núcleo", "Connections": "Conexiones",
  "Workspace & Safety": "Espacio y seguridad", "Automation & Security": "Automatización y seguridad",
  // non-developer one-click pass
  "Pick a folder on my PC": "Elegir una carpeta en mi PC",
  "Connect GitHub": "Conectar GitHub",
  "Start a voice check-in": "Iniciar chequeo por voz",
  "Explore connectors": "Explorar conectores",
  "Review my recent changes": "Revisar mis cambios recientes",
  "Explain this project plainly": "Explicar este proyecto en sencillo",
  "Plan a new feature": "Planificar una nueva función",
  "Approve & apply": "Aprobar y aplicar",
  "Ask for changes": "Pedir cambios",
  "Fast direct reply": "Respuesta rápida directa",
  "Step-by-step plan": "Plan paso a paso",
  "Plan, build & verify": "Planificar, construir y verificar",
  "Team of helpers": "Equipo de ayudantes",
  "Careful": "Cuidadoso",
  "Ask before changes": "Preguntar antes de cambiar",
  "Recommended": "Recomendado",
  "Fast": "Rápido",
  "YOLO — run without asking": "YOLO — ejecutar sin preguntar",
  "Plan only": "Solo plan",
  "Read-only plan to review": "Plan de solo lectura para revisar",
  "Careful (ask me first)": "Cuidadoso (pregúntame primero)",
  "Asks for your OK before editing files or running commands.": "Pide tu OK antes de editar archivos o ejecutar comandos.",
  "Balanced (recommended)": "Equilibrado (recomendado)",
  "Edits files freely, asks before risky or external steps.": "Edita archivos libremente y pregunta antes de pasos riesgosos o externos.",
  "Full Auto (YOLO)": "Automático total (YOLO)",
  "Runs tools and computer actions on its own without pausing for approval.": "Ejecuta herramientas y acciones en tu computadora por su cuenta sin pausar para pedir aprobación.",
  "Plan (read-only)": "Plan (solo lectura)",
  "Explores and writes a plan for you to review without editing files.": "Explora y escribe un plan para que lo revises sin editar archivos.",
  "+ Pick a folder on your PC": "+ Elegir una carpeta en tu PC",
  "+ Attach files or images...": "+ Adjuntar archivos o imágenes...",
  "@ Pick a project file or helper": "@ Elegir un archivo o ayudante",
  "/ Quick actions": "/ Acciones rápidas",
  "Extra Tools": "Herramientas extra",
  "Bundles": "Paquetes",
  "Playbooks": "Guías",
  "House Rules": "Reglas del proyecto",
  "Working now": "Trabajando ahora",
  "Ready to finish": "Listo para terminar",
  "+ Start a team task": "+ Iniciar tarea en equipo",
  "Hide team task form": "Ocultar formulario de equipo",
  "Start a team task": "Iniciar tarea en equipo",
  "Launch team": "Iniciar equipo",
  "Active folders": "Carpetas activas",
  "Build capacity": "Capacidad de compilación",
  "Helper updates": "Actualizaciones del equipo",
  "Inspect PC screen": "Ver pantalla de mi PC",
  "Fill saved login": "Rellenar inicio guardado",
  "Open full screen": "Abrir pantalla completa",
  "Exit full screen": "Salir de pantalla completa",
  "Home": "Inicio",
  "Built-in Browser": "Navegador integrado",
  "Start browser": "Iniciar navegador",
  "Separate window": "Ventana aparte",
  "Changes, in plain English": "Cambios, en lenguaje sencillo",
  "Review changes": "Revisar cambios",
  "Copy summary": "Copiar resumen",
  "Keep section": "Mantener sección",
  "Undo section": "Deshacer sección",
  "Changed section": "Sección modificada",
  "Chat memory": "Memoria del chat",
  "Automatic memory cleanup": "Limpieza automática de memoria",
  "Clean up chat memory": "Limpiar memoria del chat",
  "Active rules": "Reglas activas",
  "Folder variables": "Variables de la carpeta",
  "Safety Shield": "Escudo de seguridad",
  "Previews & Docs": "Vistas previas y docs",
  "Private window": "Ventana privada",
  "Folder on this PC": "Carpeta en esta PC",
  "Copy from GitHub": "Copiar desde GitHub",
  "Pick folder": "Elegir carpeta",
  "Start a new chat": "Iniciar un nuevo chat",
  "Pick a project folder": "Elegir una carpeta de proyecto",
  "Open built-in browser": "Abrir navegador integrado",
  "Open saved logins & passwords": "Abrir inicios y contraseñas",
  "Start or stop live voice": "Iniciar o detener voz en vivo",
  "Search actions, chats, and panels": "Buscar acciones, chats y paneles",
  "Weekly left": "Semanal restante",
  "5-hour left": "5 horas restante",
  "Open a tool, file, or webpage": "Abrir una herramienta, archivo o página web",
  "Search tools, files, or enter a webpage URL...": "Buscar herramientas, archivos o escribir una dirección web...",
  "Quick open": "Acceso rápido",
  "Open a project file": "Abrir un archivo del proyecto",
  "Helpers & Work": "Ayudantes y trabajo",
  "Chat memory & context": "Memoria del chat y contexto",
  "Extensions & Tools": "Extensiones y herramientas",
  "Recent Previews & Docs": "Vistas previas y docs recientes",
  "Active Helpers": "Ayudantes activos",
};

const PATTERNS: [RegExp, (m: RegExpExecArray) => string][] = [
  [/^(\d+) draft comments? ready$/, (m) => `${m[1]} ${m[1] === "1" ? "comentario en borrador listo" : "comentarios en borrador listos"}`],
  [/^(\d+) draft comments?$/, (m) => `${m[1]} ${m[1] === "1" ? "comentario en borrador" : "comentarios en borrador"}`],
  [/^Send (\d+) comments?$/, (m) => `Enviar ${m[1]} ${m[1] === "1" ? "comentario" : "comentarios"}`],
  [/^(\d+) of (\d+) slots$/, (m) => `${m[1]} de ${m[2]} espacios`],
  [/^Pin (\d+) · (desktop|phone)$/, (m) => `Pin ${m[1]} · ${m[2] === "desktop" ? "escritorio" : "teléfono"}`],
  [/^Click the page to drop pin (\d+)\.$/, (m) => `Haz clic en la página para soltar el pin ${m[1]}.`],
  [/^Pins stick to what you see in the frame\.$/, () => "Los pins se pegan a lo que ves en el marco."],
];

const REV = new Map<string, string>();
for (const [k, v] of Object.entries(ES)) REV.set(v, k);

const origText = new WeakMap<Text, string>();
const origAttr = new WeakMap<Element, Record<string, string>>();
const touched = new Set<Text>();
const touchedEls = new Set<Element>();
const ATTRS = ["placeholder", "aria-label", "title", "alt"];
let applying = false;

function tr(s: string): string | null {
  const key = s.trim();
  if (!key) return null;
  if (ES[key]) return ES[key];
  for (const [re, f] of PATTERNS) { const m = re.exec(key); if (m) return f(m); }
  return null;
}

function translateTree(root: Node): void {
  if (lang !== "es") return;
  applying = true;
  try {
    const w = document.createTreeWalker(root, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
    let n: Node | null = w.currentNode;
    while (n) {
      if (n.nodeType === Node.TEXT_NODE) {
        const t = n as Text; const p = t.parentElement;
        if (p && !["SCRIPT", "STYLE", "TEXTAREA", "PRE", "CODE"].includes(p.tagName) && !p.closest(".xterm, .doc, .viewer, .mono, [data-sel], .user-bubble, .lead-text, .thread-col")) {
          const cur = t.nodeValue ?? ""; const es = tr(cur);
          if (es && cur.trim() !== es) { if (!origText.has(t)) origText.set(t, cur); t.nodeValue = cur.replace(cur.trim(), es); touched.add(t); }
        }
      } else if (n.nodeType === Node.ELEMENT_NODE) {
        const el = n as Element;
        for (const a of ATTRS) {
          const v = el.getAttribute(a); if (!v) continue; const es = tr(v);
          if (es && es !== v) { const o = origAttr.get(el) ?? {}; if (!(a in o)) o[a] = v; origAttr.set(el, o); el.setAttribute(a, es); touchedEls.add(el); }
        }
      }
      n = w.nextNode();
    }
  } finally { applying = false; }
}

function restoreAll(): void {
  applying = true;
  try {
    touched.forEach((t) => { const o = origText.get(t); if (o !== undefined && t.isConnected) t.nodeValue = o; });
    touchedEls.forEach((el) => { const o = origAttr.get(el); if (o && el.isConnected) for (const [a, v] of Object.entries(o)) el.setAttribute(a, v); });
    touched.clear(); touchedEls.clear();
  } finally { applying = false; }
}

let queued = false;
function schedule(): void {
  if (lang !== "es" || queued) return;
  queued = true;
  setTimeout(() => { queued = false; translateTree(document.body); }, 0);
}

export function setLang(l: Lang): void {
  lang = l; lsSet("vc.lang", l);
  document.documentElement.lang = l;
  if (l === "en") { restoreAll(); emit("nav", "composer", "threads", "work", "settings", "outputs", "projects", "quota"); }
  else translateTree(document.body);
  syncToggle();
}

function syncToggle(): void {
  document.querySelectorAll<HTMLElement>("[data-lang-toggle] b").forEach((b) => b.classList.toggle("on", b.dataset.l === lang));
  document.querySelectorAll<HTMLElement>("[data-lang-toggle]").forEach((b) => b.setAttribute("aria-label", lang === "es" ? "Cambiar idioma. Ahora: español" : "Switch language. Now: English"));
}

export function initI18n(): void {
  document.documentElement.lang = lang;
  new MutationObserver(() => { if (!applying) schedule(); }).observe(document.body, { childList: true, subtree: true, characterData: true });
  if (lang === "es") translateTree(document.body);
  syncToggle();
  void state; void REV;
}



