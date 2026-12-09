import type { ReactNode } from "react";

import { useMainStore, type SettingsSection } from "../../app/store";
import { Modal } from "../../components/Modal";
import { t } from "../../i18n/en-US";
import { AboutSection } from "./AboutSection";
import { AccountsSection } from "./AccountsSection";
import { CodeComparisonSection } from "./CodeComparisonSection";
import {
  AppearanceSection,
  ArchitectureSection,
  GitSection,
  PerformanceSection,
  PrivacySection,
  WorktreesSection,
} from "./GeneralSections";

const CONTENT: Record<SettingsSection, () => ReactNode> = {
  appearance: () => <AppearanceSection />,
  git: () => <GitSection />,
  accounts: () => <AccountsSection />,
  architecture: () => <ArchitectureSection />,
  codeComparison: () => <CodeComparisonSection />,
  worktrees: () => <WorktreesSection />,
  performance: () => <PerformanceSection />,
  privacy: () => <PrivacySection />,
  about: () => <AboutSection />,
};

const SECTIONS: SettingsSection[] = [
  "appearance",
  "git",
  "accounts",
  "architecture",
  "codeComparison",
  "worktrees",
  "performance",
  "privacy",
  "about",
];

/** Application settings, one section at a time. */
export function SettingsDialog({ section }: { section: SettingsSection }) {
  const close = useMainStore((s) => s.closeSettings);
  const open = useMainStore((s) => s.openSettings);

  return (
    <Modal
      title={t.settings.title}
      onClose={close}
      wide
      footer={
        <>
          <span className="toolbar-spacer" />
          <button type="button" onClick={close} data-autofocus>
            {t.common.close}
          </button>
        </>
      }
    >
      <div className="settings-layout">
        <nav className="settings-nav" aria-label={t.settings.title}>
          {SECTIONS.map((item) => (
            <button
              key={item}
              type="button"
              className={item === section ? "active" : ""}
              aria-current={item === section ? "page" : undefined}
              onClick={() => open(item)}
            >
              {t.settings.sections[item]}
            </button>
          ))}
        </nav>
        <div className="settings-content">
          <h3 className="settings-heading">{t.settings.sections[section]}</h3>
          {CONTENT[section]()}
        </div>
      </div>
    </Modal>
  );
}
