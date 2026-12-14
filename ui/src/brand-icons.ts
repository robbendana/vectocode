import { icon } from "./dom";

import airtableSvg from "./assets/brands/airtable.svg?raw";
import anthropicSvg from "./assets/brands/anthropic.svg?raw";
import antigravitySvg from "./assets/brands/antigravity.svg?raw";
import asanaSvg from "./assets/brands/asana.svg?raw";
import auth0Svg from "./assets/brands/auth0.svg?raw";
import blenderSvg from "./assets/brands/blender.svg?raw";
import braveSvg from "./assets/brands/brave.svg?raw";
import canvaSvg from "./assets/brands/canva.svg?raw";
import chromeSvg from "./assets/brands/chrome.svg?raw";
import claudeSvg from "./assets/brands/claude.svg?raw";
import cloudflareSvg from "./assets/brands/cloudflare.svg?raw";
import codexSvg from "./assets/brands/codex.svg?raw";
import deepseekSvg from "./assets/brands/deepseek.svg?raw";
import discordSvg from "./assets/brands/discord.svg?raw";
import dockerSvg from "./assets/brands/docker.svg?raw";
import dropboxSvg from "./assets/brands/dropbox.svg?raw";
import exaSvg from "./assets/brands/exa.svg?raw";
import figmaSvg from "./assets/brands/figma.svg?raw";
import geminiSvg from "./assets/brands/gemini.svg?raw";
import githubSvg from "./assets/brands/github.svg?raw";
import gitlabSvg from "./assets/brands/gitlab.svg?raw";
import gmailSvg from "./assets/brands/gmail.svg?raw";
import googleCalendarSvg from "./assets/brands/google-calendar.svg?raw";
import googleDriveSvg from "./assets/brands/google-drive.svg?raw";
import googleSvg from "./assets/brands/google.svg?raw";
import grokSvg from "./assets/brands/grok.svg?raw";
import groqSvg from "./assets/brands/groq.svg?raw";
import hubspotSvg from "./assets/brands/hubspot.svg?raw";
import jiraSvg from "./assets/brands/jira.svg?raw";
import linearSvg from "./assets/brands/linear.svg?raw";
import lmstudioSvg from "./assets/brands/lmstudio.svg?raw";
import makeSvg from "./assets/brands/make.svg?raw";
import mcpSvg from "./assets/brands/mcp.svg?raw";
import mistralSvg from "./assets/brands/mistral.svg?raw";
import mongodbSvg from "./assets/brands/mongodb.svg?raw";
import n8nSvg from "./assets/brands/n8n.svg?raw";
import neonSvg from "./assets/brands/neon.svg?raw";
import notionSvg from "./assets/brands/notion.svg?raw";
import ollamaSvg from "./assets/brands/ollama.svg?raw";
import openaiSvg from "./assets/brands/openai.svg?raw";
import openrouterSvg from "./assets/brands/openrouter.svg?raw";
import perplexitySvg from "./assets/brands/perplexity.svg?raw";
import playwrightSvg from "./assets/brands/playwright.svg?raw";
import postgresSvg from "./assets/brands/postgres.svg?raw";
import puppeteerSvg from "./assets/brands/puppeteer.svg?raw";
import redisSvg from "./assets/brands/redis.svg?raw";
import sentrySvg from "./assets/brands/sentry.svg?raw";
import slackSvg from "./assets/brands/slack.svg?raw";
import stripeSvg from "./assets/brands/stripe.svg?raw";
import supabaseSvg from "./assets/brands/supabase.svg?raw";
import tavilySvg from "./assets/brands/tavily.svg?raw";
import trelloSvg from "./assets/brands/trello.svg?raw";
import upstashSvg from "./assets/brands/upstash.svg?raw";
import vercelSvg from "./assets/brands/vercel.svg?raw";
import xaiSvg from "./assets/brands/xai.svg?raw";
import zapierSvg from "./assets/brands/zapier.svg?raw";

// Authentic official SVG brand marks bundled offline from ui/src/assets/brands/*.svg.
// Generic UI chrome stays monochrome 1.5px stroke icons from dom.ts.
const BRANDS = {
  airtable: airtableSvg,
  anthropic: anthropicSvg,
  antigravity: antigravitySvg,
  asana: asanaSvg,
  auth0: auth0Svg,
  blender: blenderSvg,
  brave: braveSvg,
  canva: canvaSvg,
  chrome: chromeSvg,
  claude: claudeSvg,
  cloudflare: cloudflareSvg,
  codex: codexSvg,
  deepseek: deepseekSvg,
  discord: discordSvg,
  docker: dockerSvg,
  dropbox: dropboxSvg,
  exa: exaSvg,
  figma: figmaSvg,
  gemini: geminiSvg,
  github: githubSvg,
  gitlab: gitlabSvg,
  gmail: gmailSvg,
  "google-calendar": googleCalendarSvg,
  "google-drive": googleDriveSvg,
  google: googleSvg,
  grok: grokSvg,
  groq: groqSvg,
  hubspot: hubspotSvg,
  jira: jiraSvg,
  linear: linearSvg,
  lmstudio: lmstudioSvg,
  make: makeSvg,
  mcp: mcpSvg,
  mistral: mistralSvg,
  mongodb: mongodbSvg,
  n8n: n8nSvg,
  neon: neonSvg,
  notion: notionSvg,
  ollama: ollamaSvg,
  openai: openaiSvg,
  openrouter: openrouterSvg,
  perplexity: perplexitySvg,
  playwright: playwrightSvg,
  postgres: postgresSvg,
  puppeteer: puppeteerSvg,
  redis: redisSvg,
  sentry: sentrySvg,
  slack: slackSvg,
  stripe: stripeSvg,
  supabase: supabaseSvg,
  tavily: tavilySvg,
  trello: trelloSvg,
  upstash: upstashSvg,
  vercel: vercelSvg,
  xai: xaiSvg,
  zapier: zapierSvg,
} as const;

export type BrandKey = keyof typeof BRANDS;

// Match specific third-party products before CLI provider prefixes (e.g. "agy:supabase" -> supabase).
const ALIASES: [RegExp, BrandKey][] = [
  [/\b(google[_ -]?drive|gdrive)\b/i, "google-drive"],
  [/\b(google[_ -]?calendar|gcal)\b/i, "google-calendar"],
  [/\bgmail\b/i, "gmail"],
  [/\b(chrome[_ -]?devtools|google[_ -]?chrome|chrome)\b/i, "chrome"],
  [/\b(google[_ -]?workspace|gdocs|gsheets|gslides|google)\b/i, "google"],
  [/\bgithub\b/i, "github"],
  [/\bgitlab\b/i, "gitlab"],
  [/\bnotion\b/i, "notion"],
  [/\bslack\b/i, "slack"],
  [/\blinear\b/i, "linear"],
  [/\bfigma\b/i, "figma"],
  [/\bstripe\b/i, "stripe"],
  [/\bsupabase\b/i, "supabase"],
  [/\bcanva\b/i, "canva"],
  [/\bvercel\b/i, "vercel"],
  [/\bblender\b/i, "blender"],
  [/\bplaywright\b/i, "playwright"],
  [/\bpuppeteer\b/i, "puppeteer"],
  [/\bauth0\b/i, "auth0"],
  [/\b(postgres|postgresql)\b/i, "postgres"],
  [/\b(jira|atlassian)\b/i, "jira"],
  [/\bhubspot\b/i, "hubspot"],
  [/\bcloudflare\b/i, "cloudflare"],
  [/\bn8n\b/i, "n8n"],
  [/\bzapier\b/i, "zapier"],
  [/\b(make\.com|integromat)\b/i, "make"],
  [/\b(upstash|context7)\b/i, "upstash"],
  [/\bbrave\b/i, "brave"],
  [/\btavily\b/i, "tavily"],
  [/\bexa\b/i, "exa"],
  [/\bperplexity\b/i, "perplexity"],
  [/\bsentry\b/i, "sentry"],
  [/\bdocker\b/i, "docker"],
  [/\bdiscord\b/i, "discord"],
  [/\bairtable\b/i, "airtable"],
  [/\btrello\b/i, "trello"],
  [/\b(mongodb|mongo)\b/i, "mongodb"],
  [/\bredis\b/i, "redis"],
  [/\bneon\b/i, "neon"],
  [/\bdropbox\b/i, "dropbox"],
  [/\basana\b/i, "asana"],
  [/\b(antigravity|agy)\b/i, "antigravity"],
  [/\bgemini\b/i, "gemini"],
  [/\bclaude\b/i, "claude"],
  [/\banthropic\b/i, "anthropic"],
  [/\bcodex\b/i, "codex"],
  [/\b(openai|chatgpt)\b/i, "openai"],
  [/\bollama\b/i, "ollama"],
  [/\b(lm[_ -]?studio|lmstudio)\b/i, "lmstudio"],
  [/\b(xai|x\.ai)\b/i, "xai"],
  [/\bgrok\b/i, "grok"],
  [/\bgroq\b/i, "groq"],
  [/\bdeepseek\b/i, "deepseek"],
  [/\bmistral\b/i, "mistral"],
  [/\bopenrouter\b/i, "openrouter"],
  [/^mcp$/i, "mcp"],
];

let svgUid = 0;

// Namespace internal SVG defs/mask/gradient IDs per render so repeated logos
// (including hidden panels) never collide on url(#...) references.
function renderOfficialSvg(raw: string, size: number): string {
  let out = raw.trim();
  if (out.includes('id="')) {
    const prefix = `vcbi${++svgUid}_`;
    const ids = new Set<string>();
    out.replace(/\bid="([^"]+)"/g, (_, id: string) => {
      ids.add(id);
      return _;
    });
    for (const id of ids) {
      const next = prefix + id;
      out = out.split(`id="${id}"`).join(`id="${next}"`);
      out = out.split(`url(#${id})`).join(`url(#${next})`);
      out = out.split(`href="#${id}"`).join(`href="#${next}"`);
    }
  }
  return out.replace("<svg", `<svg width="${size}" height="${size}" focusable="false"`);
}

export function matchBrandKey(hint: string): BrandKey | null {
  const s = (hint || "").trim();
  if (!s) return null;
  const low = s.toLowerCase();
  if (Object.hasOwn(BRANDS, low)) return low as BrandKey;
  for (const [re, key] of ALIASES) {
    if (re.test(s)) return key;
  }
  return null;
}

export function brandIcon(hint: string, size = 20, fallbackIcon = "plug"): string {
  const low = (hint || "").trim().toLowerCase();
  if (low === "mcp_builtin" || low.includes("vectocode-tools") || low === "builtin") {
    return `<span class="vc-brand-ic is-mono" style="width:${size}px;height:${size}px" aria-hidden="true">${icon("monitor", Math.max(14, size - 4))}</span>`;
  }
  if (low === "local") {
    return `<span class="vc-brand-ic is-mono" style="width:${size}px;height:${size}px" aria-hidden="true">${icon("monitor", Math.max(14, size - 4))}</span>`;
  }
  const key = matchBrandKey(hint);
  if (!key) {
    return `<span class="vc-brand-ic is-mono" style="width:${size}px;height:${size}px" aria-hidden="true">${icon(fallbackIcon, Math.max(14, size - 4))}</span>`;
  }
  return `<span class="vc-brand-ic" data-brand="${key}" style="width:${size}px;height:${size}px" aria-hidden="true">${renderOfficialSvg(BRANDS[key], size)}</span>`;
}
