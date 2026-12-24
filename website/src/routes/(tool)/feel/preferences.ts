import { createLocalStorage, createPreference } from "@ui-sdk/core";

export const sound = createPreference({
  attribute: "data-sound",
  defaultValue: "off",
  storage: createLocalStorage("starlightpdf:sound"),
  values: ["off", "on"],
});

export const vibration = createPreference({
  attribute: "data-vibration",
  defaultValue: "on",
  storage: createLocalStorage("starlightpdf:vibration"),
  values: ["off", "on"],
});
