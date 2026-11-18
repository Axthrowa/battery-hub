// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useTranslation } from "react-i18next";
import { useSettings } from "../../context/SettingsContext";

import { PickRow, Section } from "./controls";
import type { SettingsModalProps } from "../SettingsModal";

export function ImagesTab({ requestImage }: { requestImage: SettingsModalProps["requestImage"] }) {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const chooseImage = async (which: "background" | "devices") => {
    const uri = await requestImage(which);
    if (uri) await update({ [which === "background" ? "backgroundImage" : "devicesImage"]: uri });
  };

  return (
    <Section title={t("images")}>
      <PickRow
        label={t("backgroundImage")}
        hint={t("imageAutoHint")}
        current={settings.backgroundImage ? t("imageSet") : null}
        fallback={t("imageNone")}
        onChoose={() => void chooseImage("background")}
        onClear={() => void update({ backgroundImage: null })}
        chooseLabel={t("choose")}
        clearLabel={t("remove")}
        testLabel={t("test")}
      />
      <PickRow
        label={t("devicesImage")}
        hint={t("imageAutoHint")}
        current={settings.devicesImage ? t("imageSet") : null}
        fallback={t("imageNone")}
        onChoose={() => void chooseImage("devices")}
        onClear={() => void update({ devicesImage: null })}
        chooseLabel={t("choose")}
        clearLabel={t("remove")}
        testLabel={t("test")}
      />
    </Section>
  );
}
