// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useTranslation } from "react-i18next";
import { useGameStatus } from "../hooks/useGameStatus";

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
  const game = useGameStatus().active;
  const short = game?.estimates.filter((estimate) => estimate.short) ?? [];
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
      {game ? (
        <p className={`game-pill${short.length ? " is-short" : ""}`} role="status">
          <span className="game-pill-title">{t("gameActive", { game: game.label, rate: game.rateHz })}</span>
          {short.map((estimate) => (
            <span key={estimate.historyKey ?? estimate.name} className="game-pill-warn">
              {t("gameShort", {
                device: estimate.name,
                minutes: `${estimate.guessed ? "~" : ""}${estimate.minutes}`,
                match: game.matchMinutes,
              })}
            </span>
          ))}
        </p>
      ) : null}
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
