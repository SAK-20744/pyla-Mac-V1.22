import React from "react";

import { parse, stringify } from "smol-toml";

import {
  ArrowDown,
  ArrowUp,
  FolderOpen,
  Plus,
  Save,
  Trash2,
  X,
} from "lucide-react";

import { brawlersByKey } from "./brawler-catalog";
import { assignedStyle, assignStyle, styleName, styleOptions, styleRules, withStyleRules } from "./playstyle-rules";
import { BrawlerPicker } from "./brawler-picker";
import { useScrollEdges } from "./scroll-edges";

import { Button } from "../ui/Button";
import { Dropdown } from "./dropdown";
import { Checkbox } from "../ui/Checkbox";
import { Disclosure } from "./disclosure";
import { NumberSetting } from "./number-setting";
import { hasQueueTarget, playerTag, queueMoveLimit, rosterKey, validTag } from "../roster.cjs";

const trioShowdown = "trio_showdown";
const defaultAbilities = ["super", "gadget", "hypercharge"];
const defaultEntry = {
  brawler: "", style: "balanced", matches: 0, wins: 0, trophies: 0,
  reach: 0.43, super_reach: 0.43, retreat_range: 0, projectile_speed: 0.6, hold_seconds: 0,
  gadget_mode: "legacy", gadget_range: 0.24,
  lob: false, super_lob: false, manual_selection: false, abilities: defaultAbilities,
};

function isDefaultEntry(row) {
  return Object.entries(row).every(([key, value]) => {
    if (key === "abilities") {
      return Array.isArray(value) && value.length === defaultAbilities.length
        && defaultAbilities.every(ability => value.includes(ability));
    }
    return Object.hasOwn(defaultEntry, key) && value === defaultEntry[key];
  });
}
export const gameModes = [
  ["auto", "Automatic"],
  ["brawl_ball", "Brawl Ball"],
  ["brawl_hockey", "Brawl Hockey (preview)"],
  ["solo_showdown", "Solo Showdown"],
  ["duo_showdown", "Duo Showdown"],
  [trioShowdown, "Trio Showdown"],
];
export const customActions = [
  ["objectives", "Collect objectives"],
  ["opponents", "Approach opponents"],
  ["allies", "Follow allies"],
  ["explore", "Explore"],
  ["hold", "Hold position"],
];

export function readProfile(profile) {
  try {
    const doc = parse(profile);
    const tag = playerTag(doc.player_tag);
    if (doc.player_tag !== undefined && (typeof doc.player_tag !== "string" || (tag && !validTag(tag)))) {
      throw new Error("Enter a valid player tag for this profile.");
    }
    for (const [field, label] of [["trophy_region", "Trophy counter region"], ["viewport", "Game area"]]) {
      const bounds = doc[field];
      if (bounds === undefined) continue;
      if (!Array.isArray(bounds) || bounds.length !== 4
        || !bounds.every(value => Number.isFinite(value) && value >= 0 && value <= 1)
        || bounds[0] >= bounds[2] || bounds[1] >= bounds[3]) {
        throw new Error(`${label} needs [left, top, right, bottom] coordinates from 0 to 1 with positive width and height.`);
      }
    }

    if (
      doc.queue !== undefined &&
      (!Array.isArray(doc.queue) ||
        doc.queue.some(
          (row) => !row || typeof row !== "object" || Array.isArray(row),
        ))
    ) {
      throw new Error("Each brawler needs its own [[queue]] table.");
    }

    const queue = doc.queue ?? [{}];
    const library = doc.pyla_styles ?? {};
    if (typeof library !== "object" || Array.isArray(library) || Object.keys(library).length > 32 ||
      Object.entries(library).some(([name, code]) => !name.trim() || Array.from(name).length > 80 ||
        ["__proto__", "prototype", "constructor"].includes(name) || typeof code !== "string" ||
        !code.trim() || new TextEncoder().encode(code).length > 65536)) {
      throw new Error("Invalid Pyla playstyle library.");
    }
    for (const { style } of queue) {
      if (style === undefined || ["balanced", "support", "survive", "custom"].includes(style)) continue;
      if (typeof style !== "string" || !style.startsWith("pyla:") || !Object.hasOwn(library, style.slice(5))) {
        throw new Error("The queue references an unknown playstyle.");
      }
    }
    if (doc.default_playstyle !== undefined || doc.brawler_playstyles !== undefined) {
      const rules = doc.brawler_playstyles ?? {};
      const allowed = new Set(styleOptions(library).map(([key]) => key));
      if (!allowed.has(doc.default_playstyle ?? "balanced") || typeof rules !== "object" || Array.isArray(rules)
          || Object.entries(rules).some(([name, value]) => !name || rosterKey(name) !== name || !allowed.has(value))) {
        throw new Error("Invalid default or brawler playstyle.");
      }
    }
    const migrated = queue.some((row) => Object.hasOwn(row, trioShowdown));
    if (migrated) {
      const flags = queue.map((row) => row[trioShowdown] ?? false);
      if (flags.some((flag) => typeof flag !== "boolean")) {
        throw new Error("Trio Showdown scoring must be a boolean.");
      }
      if (doc.game_mode === undefined && flags.every(Boolean)) {
        doc.game_mode = trioShowdown;
      }
      for (const row of queue) delete row[trioShowdown];
    }
    if (doc.game_mode !== undefined && !gameModes.some(([value]) => value === doc.game_mode)) {
      throw new Error("Unknown game mode.");
    }
    if (doc.custom_priorities !== undefined && (
      !Array.isArray(doc.custom_priorities) || doc.custom_priorities.length !== customActions.length ||
      !customActions.every(([value]) => doc.custom_priorities.includes(value))
    )) {
      throw new Error("Custom playstyle priorities must contain each action once.");
    }
    if (
      queue.some(
        (row) => row.brawler !== undefined && typeof row.brawler !== "string",
      )
    ) {
      throw new Error("Brawler names must be text.");
    }
    if (
      queue.some(
        (row) =>
          row.manual_selection !== undefined &&
          typeof row.manual_selection !== "boolean",
      )
    ) {
      throw new Error("Manual selection must be true or false.");
    }
    for (const [index, entry] of queue.entries()) {
      for (const field of ["matches", "wins", "trophies"]) {
        const value = entry[field];
        if (value !== undefined && (!Number.isInteger(value) || value < 0))
          throw new Error(
            `Queue entry ${index + 1}: ${field} must be a nonnegative whole number.`,
          );
      }
    }

    const unlimited = queue.findIndex(
      (entry, index) => index < queue.length - 1 && !hasQueueTarget(entry),
    );
    const missingName = queue.findIndex(
      (entry) => entry.manual_selection && !entry.brawler?.trim(),
    );

    const issue = !queue.length
      ? "Add a brawler before starting."
      : missingName !== -1
        ? `Name the brawler for manual selection in queue entry ${missingName + 1}.`
        : unlimited === -1
          ? null
          : `Set a match, win or trophy target for queue entry ${unlimited + 1}.`;

    const issueIndex =
      missingName >= 0 ? missingName : unlimited >= 0 ? unlimited : null;
    if (!doc.default_playstyle && !Object.keys(doc.brawler_playstyles ?? {}).length && queue.some(row => row.style && row.style !== "balanced")) {
      const { base, overrides } = styleRules(doc);
      if (queue.every(row => (row.style ?? "balanced") === (assignedStyle(overrides, row.brawler) ?? base))) {
        return { doc: withStyleRules(doc, base, overrides), issue, issueIndex, migrated: true };
      }
    }
    return { doc, issue, issueIndex, migrated };
  } catch (e) {
    return { error: e.message };
  }
}

export function Profile({
  profile,
  parsed,
  setProfile,
  name,
  open,
  save,
  saved,
  exportProfile,
  busy,
  active,
  editing,
  setEditing,
  editorFocus,
  selectEntry,
  finishEditing,
  move,
  remove,
  raw,
  setRaw,
  stats,
}) {
  const source = React.useRef(null);
  const profileFeedback = React.useId();
  React.useEffect(() => {
    if (raw) source.current?.focus();
  }, [raw]);

  const { doc, error, issue } = parsed;

  const rows = doc?.queue ?? [{}];
  const placeholder = rows.length === 1 && isDefaultEntry(rows[0]);
  const catalogQueue = placeholder ? [] : rows;
  const lastEntry = catalogQueue.at(-1);
  const canAddUnlimited = !lastEntry || hasQueueTarget(lastEntry);
  const entry = rows[editing];
  function edit(next) {
    setProfile(stringify({ ...doc, queue: next }));
  }

  function add(entry) {
    const next = [...catalogQueue];
    const existing = entry.brawler
      ? next.findIndex(
          (row) => rosterKey(row.brawler ?? "") === rosterKey(entry.brawler),
        )
      : -1;
    if (existing >= 0) {
      next[existing] = { ...next[existing], ...entry };
      selectEntry(existing);
    } else {
      const last = next.at(-1);
      const index = hasQueueTarget(entry) && last && !hasQueueTarget(last)
        ? next.length - 1 : next.length;
      next.splice(index, 0, entry);
      selectEntry(index);
    }
    edit(next);
  }

  return (
    <section className="page brawlers-page">
      <header className="tools spread profile-heading">
        <h1>Brawlers</h1>
        <div className="tools">
          <span className="muted brawler-profile-name">{name}</span>
          {saved && <span className="hint" role="status">Saved</span>}
          <Button variant="outline" onClick={open} disabled={busy || active}>
            <FolderOpen /> Open
          </Button>
          <Button variant="outline" onClick={exportProfile} disabled={busy || !!issue || !!error}>
            Export profile…
          </Button>
          <Button onClick={save} disabled={busy}>
            <Save /> Save
          </Button>
        </div>
      </header>

      <div className="switcher" role="group" aria-label="Profile view">
        {["Brawler queue", "TOML source"].map((label, index) => (
          <Button
            key={label}
            variant={raw === !!index ? "secondary" : "ghost-muted"}
            aria-pressed={raw === !!index}
            onClick={() => setRaw(!!index)}
          >
            {label}
          </Button>
        ))}
        {!raw && !error && (
          <Button
            variant="ghost-muted"
            disabled={active || busy || !canAddUnlimited}
            title="Add a blank entry for the current in-game brawler"
            onClick={() => add({ matches: 0 })}
          >
            <Plus /> Add brawler
          </Button>
        )}
      </div>

      {raw ? (
        <>
          {(error || issue) && (
            <p id={profileFeedback} className="field-error" role="status">
              {error || issue}
            </p>
          )}
          <textarea
            ref={source}
            className="code"
            spellCheck={false}
            aria-label="TOML source"
            aria-invalid={Boolean(error || issue) || undefined}
            aria-describedby={error || issue ? profileFeedback : undefined}
            value={profile}
            readOnly={active}
            onChange={(e) => setProfile(e.target.value)}
          />
        </>
      ) : error ? (
        <p role="alert">Fix the profile in TOML source. {error}</p>
      ) : (
        <div className="catalog-workspace">
          {(issue || !canAddUnlimited) && (
            <p className="hint">{issue || "Only the last entry can run without a target."}</p>
          )}
          <BrawlerPicker
            add={add}
            rows={catalogQueue}
            editing={active ? null : entry}
            readOnly={active}
            setEditing={setEditing}
            stats={stats}
          >
            {entry && !active && (
              <QueueEditor
                key={editorFocus}
                {...{ editing, entry, rows, doc, setProfile, edit, move, remove, finishEditing }}
                disabled={active || busy}
              />
            )}
          </BrawlerPicker>
        </div>
      )}
    </section>
  );
}

function QueueEditor({ editing, entry, rows, doc, setProfile, edit, move, remove, finishEditing, disabled }) {
  const [editor, edges] = useScrollEdges(editing);
  React.useLayoutEffect(() => {
    editor.current.scrollIntoView({ block: "nearest" });
    editor.current.focus({ preventScroll: true });
  }, [editor]);

  const moveLimit = queueMoveLimit(rows);
  const preset = brawlersByKey.get(rosterKey(entry.brawler ?? ""))?.combat;
  const selected = { ...defaultEntry, ...preset, ...entry };
  const rules = styleRules(doc);
  const enabledAbilities = Array.isArray(selected?.abilities)
    ? selected.abilities
    : defaultAbilities;

  function field(key, value) {
    edit(
      rows.map((row, index) =>
        index === editing ? { ...row, [key]: value } : row,
      ),
    );
  }

  function shiftEntry(offset) {
    const target = editing + offset;
    if (target + offset < 0 || target + offset >= moveLimit) {
      editor.current?.focus({ preventScroll: true });
    }
    move(editing, target);
  }

  return (
    <div
      className="queue-editor overflow-fade"
      ref={editor}
      data-overflow-start={edges.start}
      data-overflow-end={edges.end}
      role="region"
      aria-label="Queue entry editor"
      onKeyDown={(event) => {
        if (event.key !== "Escape" || event.defaultPrevented || event.nativeEvent.isComposing ||
            !event.currentTarget.contains(event.target) || event.target.closest('[aria-expanded="true"][role="combobox"]')) return;
        event.preventDefault();
        finishEditing();
      }}
      tabIndex={-1}
    >
      <div className="tools spread">
        <h2>Edit entry {editing + 1}</h2>
        <Button
          size="icon-sm"
          variant="ghost-muted"
          title="Close editor (Esc)"
          aria-label="Close editor"
          aria-keyshortcuts="Escape"
          onClick={finishEditing}
        >
          <X aria-hidden="true" />
        </Button>
      </div>
      <div className="tools editor-name">
        <input
          placeholder="Current brawler"
          aria-label="Brawler"
          value={selected.brawler ?? ""}
          onChange={(e) => field("brawler", e.target.value)}
        />

        <Button
          variant="ghost"
          size="icon-sm"
          aria-label="Move up"
          disabled={editing === 0 || editing >= moveLimit}
          onClick={() => shiftEntry(-1)}
        >
          <ArrowUp />
        </Button>

        <Button
          variant="ghost"
          size="icon-sm"
          aria-label="Move down"
          disabled={editing + 1 >= moveLimit}
          onClick={() => shiftEntry(1)}
        >
          <ArrowDown />
        </Button>

        <Button
          variant="ghost"
          size="icon-sm"
          aria-label="Remove"
          onClick={() => remove(editing)}
        >
          <Trash2 />
        </Button>
      </div>

      <div className="fields editor-targets">
        {[
          ["matches", "Matches"],
          ["wins", "Wins"],
          ["trophies", "Target trophies"],
        ].map(([key, label]) => (
          <NumberSetting
            key={key}
            label={label}
            value={selected[key] ?? 0}
            onChange={(value) => field(key, value)}
          />
        ))}

      </div>
      <div className="fields editor-options">
        {selected.brawler?.trim() && <label>
          Brawler playstyle
          <Dropdown
            label="Brawler playstyle"
            value={assignedStyle(rules.overrides, selected.brawler) ?? ""}
            disabled={disabled}
            onChange={value => setProfile(stringify(assignStyle(doc, selected.brawler, value)))}
            options={[["", `Default (${styleName(rules.base)})`], ...styleOptions(doc.pyla_styles)]}
          />
        </label>}
        <label>
          Brawler selection
          <Dropdown
            label="Brawler selection"
            value={selected.manual_selection ? "manual" : "automatic"}
            disabled={!selected.brawler?.trim()}
            onChange={(value) =>
              field("manual_selection", value === "manual")
            }
            options={[
              ["automatic", "Automatic"],
              ["manual", "Confirm in lobby"],
            ]}
          />
        </label>
      </div>

      <Disclosure title="Combat settings">
        <Button
          variant="ghost-muted"
          size="sm"
          disabled={!preset}
          onClick={() =>
            edit(
              rows.map((row, n) =>
                n === editing
                  ? { ...row, ...preset, abilities: defaultAbilities }
                  : row,
              ),
            )
          }
        >
          Use brawler defaults
        </Button>
        <label>
          Gadget aiming
          <Dropdown
            label="Gadget aiming"
            value={selected.gadget_mode}
            onChange={value => field("gadget_mode", value)}
            options={[
              ["legacy", "Original (tap or script)"],
              ["tap", "Tap only"],
              ["direction", "Directional · lead enemy"],
              ["place", "Deploy at target"],
              ["cover", "Cover · Spike Life Plant"],
              ["deny", "Block approach · Gale Twister"],
            ]}
          />
        </label>
        {!["legacy", "tap"].includes(selected.gadget_mode) && <>
          <NumberSetting
            label="Gadget range (screen heights)"
            min={0.05} max={2} step="any"
            value={selected.gadget_range}
            onChange={value => field("gadget_range", value)}
          />
          <p className="hint">
            Match the equipped gadget in game. Use Tap only if dragging
            does not show an aim indicator. Range starts at an estimate.
          </p>
        </>}
        <NumberSetting
          className="hold-field"
          label="Attack hold time (s)"
          max={8}
          step="any"
          value={selected.hold_seconds ?? 0}
          onChange={(value) => field("hold_seconds", value)}
        />
        {selected.hold_seconds > 0 && (
          <p className="hint">
            Charged attacks need multitouch input. Losing the target or
            pausing cancels the charge.
          </p>
        )}

        <div className="fields">
          {[
            ["reach", "Attack range", 0.05, 2],
            ["retreat_range", "Retreat range", 0, 2],
            ["super_reach", "Super range", 0.05, 2],
            ["projectile_speed", "Projectile speed", 0],
          ].map(([key, label, min, max]) => (
            <NumberSetting
              key={key}
              label={label}
              min={min}
              max={max}
              step="any"
              value={selected[key]}
              onChange={(value) => field(key, value)}
            />
          ))}
        </div>

        {entry.projectile_speed !== undefined && (
          <Button
            variant="ghost-muted"
            size="sm"
            onClick={() => field("projectile_speed", undefined)}
          >
            Restore default speed ({preset?.projectile_speed ?? defaultEntry.projectile_speed})
          </Button>
        )}
        <p className="hint">
          Range uses screen heights. Speed uses screen heights per
          second. Aim prediction is on by default. Set speed to zero to disable it.
        </p>

        <div className="toggles">
          <label>
            <Checkbox
              aria-label="Attack ignores walls"
              checked={selected.lob === true}
              onCheckedChange={(checked) => field("lob", checked)}
            />
            Attack ignores walls
          </label>

          <label>
            <Checkbox
              aria-label="Super ignores walls"
              checked={selected.super_lob === true}
              onCheckedChange={(checked) => field("super_lob", checked)}
            />
            Super ignores walls
          </label>

          {defaultAbilities.map((ability) => (
            <label key={ability}>
              <Checkbox
                aria-label={ability}
                checked={enabledAbilities.includes(ability)}
                onCheckedChange={(checked) =>
                  field(
                    "abilities",
                    checked
                      ? [...enabledAbilities, ability]
                      : enabledAbilities.filter((item) => item !== ability),
                  )
                }
              />
              {ability[0].toUpperCase() + ability.slice(1)}
            </label>
          ))}
        </div>
      </Disclosure>
    </div>
  );
}
