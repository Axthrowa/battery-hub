// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useTranslation } from "react-i18next";

export function OverviewPanel({
  searching,
  onlineCount,
  lowCount,
  chargingCount,
}: {
  searching: boolean;
  onlineCount: number;
  lowCount: number;
  chargingCount: number;
}) {
  const { t } = useTranslation();
  return (
    <section className="hero-panel" aria-label={t("overview")}>
      <div className="hero-topline">
        <div>
          <p className="section-kicker">{t("overview")}</p>
          <h2 className="hero-title">{t("heroTitle")}</h2>
          <p className="hero-description">{t("heroDescription")}</p>
        </div>
        <span className={`live-pill${searching ? " is-busy" : ""}`} role="status">
          <span className="live-dot" />
          {searching ? t("refreshing") : `${onlineCount} ${t("online").toLowerCase()}`}
        </span>
      </div>
      <div className="overview">
        <div className="overview-stat">
          <span className="overview-value">{onlineCount}</span>
          <span className="overview-label">{t("connectedDevices")}</span>
        </div>
        <div className="overview-stat">
          <span className="overview-value">{lowCount}</span>
          <span className="overview-label">{t("lowBatteryCount")}</span>
        </div>
        <div className="overview-stat">
          <span className="overview-value">{chargingCount}</span>
          <span className="overview-label">{t("chargingCount")}</span>
        </div>
      </div>
    </section>
  );
}
