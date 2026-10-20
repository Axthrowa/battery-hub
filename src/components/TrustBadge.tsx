// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useTranslation } from "react-i18next";
import type { DeviceTrust } from "../lib/bridge";

/** How far a reading can be trusted. `quiet` hides the ordinary cases
 *  (proven, standard) so the card only speaks up when it matters. */
export function TrustBadge({ trust, quiet = false }: { trust: DeviceTrust | undefined; quiet?: boolean }) {
  const { t } = useTranslation();
  if (!trust || (quiet && (trust === "proven" || trust === "standard"))) return null;
  const label = {
    proven: t("trustProven"),
    documented: t("trustDocumented"),
    standard: t("trustStandard"),
    taught: t("trustTaught"),
  }[trust];
  const hint = {
    proven: t("trustProvenHint"),
    documented: t("trustDocumentedHint"),
    standard: t("trustStandardHint"),
    taught: t("trustTaughtHint"),
  }[trust];
  return (
    <span className={`trust-badge is-${trust}`} title={hint}>
      {label}
    </span>
  );
}
