import { useTranslation } from "react-i18next";
import RibbonGroup from "./RibbonGroup";
import RibbonButton from "./RibbonButton";
import { settingsIcon, helpIcon, infoIcon, terminalIcon, chatIcon } from "./icons";

export type ViewMode = "terminal" | "chat";

interface HomeTabProps {
  onSettingsClick?: () => void;
  viewMode?: ViewMode;
  onViewModeChange?: (mode: ViewMode) => void;
}

export default function HomeTab({ onSettingsClick, viewMode = "terminal", onViewModeChange }: HomeTabProps) {
  const { t } = useTranslation("ribbon");

  return (
    <div className="ribbon-content">
      <div className="ribbon-groups">
        <RibbonGroup label="View">
          <RibbonButton
            icon={terminalIcon}
            label="Terminal"
            active={viewMode === "terminal"}
            onClick={() => onViewModeChange?.("terminal")}
          />
          <RibbonButton
            icon={chatIcon}
            label="Chat"
            active={viewMode === "chat"}
            onClick={() => onViewModeChange?.("chat")}
          />
        </RibbonGroup>

        <RibbonGroup label={t("home.general")}>
          <RibbonButton
            icon={settingsIcon}
            label={t("home.settings")}
            onClick={onSettingsClick}
          />
        </RibbonGroup>

        <RibbonGroup label={t("home.help")}>
          <RibbonButton icon={helpIcon} label={t("home.helpBtn")} />
          <RibbonButton icon={infoIcon} label={t("home.about")} />
        </RibbonGroup>
      </div>
    </div>
  );
}
