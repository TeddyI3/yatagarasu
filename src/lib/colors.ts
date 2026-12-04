// Colors the user can give to folders and accounts: the macOS system palette,
// which sits well with the light and dark themes, plus a custom color.
import { t } from "./i18n";

export const PALETTE: { value: string; readonly label: string }[] = [
  { value: "#ff3b30", get label() { return t("Red"); } },
  { value: "#ff9500", get label() { return t("Orange"); } },
  { value: "#ffcc00", get label() { return t("Yellow"); } },
  { value: "#34c759", get label() { return t("Green"); } },
  { value: "#30b0c7", get label() { return t("Teal"); } },
  { value: "#007aff", get label() { return t("Blue"); } },
  { value: "#5856d6", get label() { return t("Indigo"); } },
  { value: "#af52de", get label() { return t("Purple"); } },
  { value: "#ff2d55", get label() { return t("Pink"); } },
  { value: "#a2845e", get label() { return t("Brown"); } },
  { value: "#8e8e93", get label() { return t("Gray"); } },
];

/** Only `#rrggbb`: the value ends up in `style`, nothing else may get through (AUD-019). */
export const isColor = (c: unknown): c is string => typeof c === "string" && /^#[0-9a-f]{6}$/i.test(c);
