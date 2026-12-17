import { useEffect, useState } from "react";
import { Activity, ArrowUpRight, Bug, FileSliders, Gamepad2, History, Monitor, PanelLeft, Settings, Trophy } from "lucide-react";
import { IconButton } from "../ui/IconButton";
import { SidebarGroup, SidebarHeader, SidebarMenu, SidebarMenuItem, sidebarMenuButtonVariants } from "../ui/Sidebar";
import { msg, t } from "./i18n";

const pages = [
  ["session", msg("Dashboard"), Monitor],
  ["profile", msg("Brawlers"), FileSliders],
  ["playstyles", msg("Playstyles"), Gamepad2],
  ["push", msg("Push all to"), Trophy],
  ["history", msg("History"), History],
  ["logs", msg("Logs"), Activity],
  ["debug", msg("Debug"), Bug],
];

export function AppSidebar({ page, navigate, toggle, background, onError }) {
  const [release, setRelease] = useState(null);
  useEffect(() => {
    if (background) return;
    let active = true;
    async function check() {
      try {
        const tag = await window.alyp.request("checkRelease");
        if (active) setRelease(tag);
      } catch {
        return;
      }
    }
    check();
    const timer = setInterval(check, 5 * 60 * 1000);
    return () => {
      active = false;
      clearInterval(timer);
    };
  }, [background]);
  function link(key, label, Icon) {
    const active = page === key || (key === "settings" && page === "calibration");
    return (
      <button
        className={sidebarMenuButtonVariants()}
        data-slot="sidebar-menu-button"
        data-active={active}
        aria-keyshortcuts={key === "settings" ? "Control+, Meta+," : undefined}
        aria-current={active ? (page === key ? "page" : "location") : undefined}
        onClick={() => navigate(key)}
      >
        <Icon aria-hidden="true" />
        <span>{t(label)}</span>
      </button>
    );
  }
  return (
    <aside id="app-sidebar" data-app-sidebar>
      <SidebarHeader>
        <div className="brandbar">
          <IconButton icon={PanelLeft} label={t("Hide sidebar")} {...toggle} />
          <img src="brand.png" alt="" width="23" height="23" />
          <b>Alyp</b>
        </div>
      </SidebarHeader>
      <SidebarGroup aria-label={t("Workspace")}>
        <SidebarMenu>
          {pages.map(([key, label, Icon]) => (
            <SidebarMenuItem key={key}>{link(key, label, Icon)}</SidebarMenuItem>
          ))}
        </SidebarMenu>
      </SidebarGroup>
      <div className="sidebar-changelog">
        <details>
          <summary>{t("Changelog")}</summary>
          <section className="sidebar-release">
            <h2>1.1.5</h2>
            <ul>
              <li>More reliable trophy reads and queue stopping.</li>
              <li>Smoother steering, target tracking, and Showdown support.</li>
              <li>Escape from lingering damage and partially hidden zones.</li>
              <li>Thunder Frogs throws now match the target distance.</li>
              <li>Brawl Ball passes lead moving teammates and check for interceptions.</li>
              <li>Look for scoring lanes when the goal is off-center.</li>
              <li>Avoid marked damage with smooth steering on or off.</li>
              <li>Choose how to aim each brawler’s gadget.</li>
              <li>Localizations and fixes for clipped controls and Debug preview.</li>
            </ul>
          </section>
        </details>
      </div>
      <div className="sidebar-settings">
        {link("settings", msg("Settings"), Settings)}
        {release && (
          <div className="sidebar-update">
            <button type="button" className="release-notice"
              title={t("Open Alyp {version} on GitHub", { version: release })}
              aria-label={t("Update available: open Alyp {version} on GitHub", { version: release })}
              onClick={() => window.alyp.request("openRelease").catch(onError)}>
              <span>{t("Update")}</span> <ArrowUpRight size={14} aria-hidden="true" />
            </button>
          </div>
        )}
      </div>
    </aside>
  );
}
