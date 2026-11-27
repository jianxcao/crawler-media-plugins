import fs from "node:fs";
import path from "node:path";

function stripComment(line) {
  let inSingle = false;
  let inDouble = false;
  let escaped = false;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i];
    if (escaped) {
      escaped = false;
      continue;
    }
    if (inDouble && ch === "\\") {
      escaped = true;
      continue;
    }
    if (ch === "'" && !inDouble) inSingle = !inSingle;
    else if (ch === '"' && !inSingle) inDouble = !inDouble;
    else if (ch === "#" && !inSingle && !inDouble) {
      return line.slice(0, i);
    }
  }
  return line;
}

function splitTopLevelItems(inner) {
  const parts = [];
  let cur = "";
  let inSingle = false;
  let inDouble = false;
  let escaped = false;
  let depth = 0;
  for (let i = 0; i < inner.length; i += 1) {
    const ch = inner[i];
    if (escaped) {
      cur += ch;
      escaped = false;
      continue;
    }
    if (inDouble && ch === "\\") {
      cur += ch;
      escaped = true;
      continue;
    }
    if (ch === "'" && !inDouble) inSingle = !inSingle;
    else if (ch === '"' && !inSingle) inDouble = !inDouble;
    else if (!inSingle && !inDouble) {
      if (ch === "[" || ch === "{") depth += 1;
      else if (ch === "]" || ch === "}") depth -= 1;
      else if (ch === "," && depth === 0) {
        if (cur.trim()) parts.push(cur.trim());
        cur = "";
        continue;
      }
    }
    cur += ch;
  }
  if (cur.trim()) parts.push(cur.trim());
  return parts;
}

function parseTomlValue(raw) {
  const trimmed = raw.trim();
  if (trimmed === "true") return true;
  if (trimmed === "false") return false;
  if (/^-?\d+$/.test(trimmed)) return Number(trimmed);
  if (trimmed.startsWith('"') && trimmed.endsWith('"')) {
    return JSON.parse(trimmed);
  }
  if (trimmed.startsWith("'") && trimmed.endsWith("'")) {
    return trimmed.slice(1, -1);
  }
  if (trimmed.startsWith("[") && trimmed.endsWith("]")) {
    const inner = trimmed.slice(1, -1).trim();
    if (!inner) return [];
    return splitTopLevelItems(inner).map(parseTomlValue);
  }
  throw new Error(`Unsupported TOML value: ${trimmed}`);
}

export function parsePluginManifestToml(source) {
  const lines = source.split(/\r?\n/);
  const root = {};
  let current = root;
  let i = 0;

  while (i < lines.length) {
    let line = stripComment(lines[i]).trim();
    i += 1;
    if (!line) continue;

    if (line.startsWith("[[") && line.endsWith("]]")) {
      const pathParts = line.slice(2, -2).trim().split(".");
      let cursor = root;
      for (let p = 0; p < pathParts.length - 1; p += 1) {
        const key = pathParts[p];
        if (!cursor[key]) cursor[key] = {};
        cursor = Array.isArray(cursor[key]) ? cursor[key][cursor[key].length - 1] : cursor[key];
      }
      const leaf = pathParts[pathParts.length - 1];
      if (!Array.isArray(cursor[leaf])) cursor[leaf] = [];
      const item = {};
      cursor[leaf].push(item);
      current = item;
      continue;
    }

    if (line.startsWith("[") && line.endsWith("]")) {
      const pathParts = line.slice(1, -1).trim().split(".");
      let cursor = root;
      for (const key of pathParts) {
        if (!cursor[key]) cursor[key] = {};
        cursor = Array.isArray(cursor[key]) ? cursor[key][cursor[key].length - 1] : cursor[key];
      }
      current = cursor;
      continue;
    }

    const eqIdx = line.indexOf("=");
    if (eqIdx === -1) {
      throw new Error(`Invalid TOML line: ${line}`);
    }
    const key = line.slice(0, eqIdx).trim();
    let valBuf = line.slice(eqIdx + 1).trim();
    let bracketDepth = 0;
    const countBrackets = (str) => {
      let inS = false;
      let inD = false;
      let esc = false;
      for (const ch of str) {
        if (esc) {
          esc = false;
          continue;
        }
        if (inD && ch === "\\") {
          esc = true;
          continue;
        }
        if (ch === "'" && !inD) inS = !inS;
        else if (ch === '"' && !inS) inD = !inD;
        else if (!inS && !inD) {
          if (ch === "[") bracketDepth += 1;
          else if (ch === "]") bracketDepth -= 1;
        }
      }
    };
    countBrackets(valBuf);
    while (bracketDepth > 0 && i < lines.length) {
      const next = stripComment(lines[i]).trim();
      i += 1;
      if (!next) continue;
      valBuf += ` ${next}`;
      bracketDepth = 0;
      countBrackets(valBuf);
    }
    current[key] = parseTomlValue(valBuf);
  }

  return root;
}

export function discoverPluginDirs(repoRoot) {
  const pluginsRoot = path.join(repoRoot, "plugins");
  if (!fs.existsSync(pluginsRoot)) return [];
  return fs
    .readdirSync(pluginsRoot, { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map((entry) => path.join(pluginsRoot, entry.name))
    .filter((dir) => fs.existsSync(path.join(dir, "plugin.toml")))
    .sort((a, b) => a.localeCompare(b));
}

export function collectManifestCapabilities(manifest) {
  const seen = new Set();
  const out = [];
  const push = (cap) => {
    const val = String(cap ?? "").trim();
    if (val && !seen.has(val)) {
      seen.add(val);
      out.push(val);
    }
  };
  for (const comp of manifest.components ?? []) {
    for (const perm of comp.permissions ?? []) push(perm);
  }
  for (const cap of manifest.ui?.capabilities ?? []) push(cap);
  return out;
}

export function validateJsonSchemaBasics(schema, label) {
  const errors = [];
  if (!schema || typeof schema !== "object" || Array.isArray(schema)) {
    return [`${label}: schema must be a JSON object`];
  }
  const allowedTypes = new Set(["object", "array", "string", "integer", "number", "boolean"]);
  const walk = (node, nodePath) => {
    if (!node || typeof node !== "object" || Array.isArray(node)) return;
    if (node.type !== undefined) {
      if (typeof node.type !== "string" || !allowedTypes.has(node.type)) {
        errors.push(`${label} ${nodePath}: invalid type ${JSON.stringify(node.type)}`);
      }
    }
    if (node.type === "object" && node.additionalProperties === true) {
      errors.push(`${label} ${nodePath}: additionalProperties must not be true`);
    }
    if (node.properties && typeof node.properties === "object") {
      for (const [k, v] of Object.entries(node.properties)) {
        walk(v, `${nodePath}.properties.${k}`);
      }
    }
    if (node.$defs && typeof node.$defs === "object") {
      for (const [k, v] of Object.entries(node.$defs)) {
        walk(v, `${nodePath}.$defs.${k}`);
      }
    }
    if (node.items) {
      walk(node.items, `${nodePath}.items`);
    }
  };
  walk(schema, "$");
  return errors;
}
