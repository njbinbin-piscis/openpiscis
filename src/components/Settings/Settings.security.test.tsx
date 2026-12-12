import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { Provider } from "react-redux";
import { configureStore } from "@reduxjs/toolkit";
import { settingsSlice } from "../../store/slices/config";
import type { Settings as SettingsData } from "../../services/tauri";
import Settings from "./index";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (k: string) => k }),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn().mockResolvedValue(null),
}));
vi.mock("@tauri-apps/plugin-shell", () => ({
  open: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("../../i18n", () => ({ setLanguage: vi.fn() }));

const saveMock = vi.hoisted(() => vi.fn().mockResolvedValue({}));
vi.mock("../../services/tauri", async (importOriginal) => {
  const orig = await importOriginal<typeof import("../../services/tauri")>();
  const wrap = (api: object) => {
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(api)) {
      out[k] = typeof v === "function" ? vi.fn().mockResolvedValue(undefined) : v;
    }
    return out;
  };
  return {
    ...orig,
    settingsApi: {
      ...wrap(orig.settingsApi),
      getDefaultWorkspace: vi.fn().mockResolvedValue("/default/ws"),
      save: saveMock,
    },
    gatewayApi: { ...wrap(orig.gatewayApi), list: vi.fn().mockResolvedValue({ channels: [] }) },
    enterpriseCapabilityApi: {
      ...wrap(orig.enterpriseCapabilityApi),
      status: vi.fn().mockResolvedValue({}),
    },
    systemApi: wrap(orig.systemApi),
    wechatApi: wrap(orig.wechatApi),
  } as unknown as typeof orig;
});

function makeStore(settings?: Partial<SettingsData>) {
  const store = configureStore({ reducer: { settings: settingsSlice.reducer } });
  if (settings) {
    store.dispatch(settingsSlice.actions.setSettings(settings as SettingsData));
  }
  return store;
}

function renderSettings(settings?: Partial<SettingsData>) {
  return render(
    <Provider store={makeStore(settings)}>
      <Settings theme="violet" setTheme={() => {}} />
    </Provider>,
  );
}

describe("Settings → permanently allowed tools (always_allow_tools)", () => {
  beforeEach(() => vi.clearAllMocks());

  it("renders the section title, preset chips and the free-text input", () => {
    renderSettings();
    expect(screen.getByText("settings.alwaysAllowTitle")).toBeTruthy();
    expect(screen.getByText("settings.alwaysAllowDesc")).toBeTruthy();
    for (const tool of ["browser", "code_run", "desktop_automation", "process_control"]) {
      expect(screen.getByRole("button", { name: new RegExp(`\\+ ${tool}`) })).toBeTruthy();
    }
    const input = screen.getByPlaceholderText("settings.alwaysAllowPlaceholder");
    expect((input as HTMLInputElement).value).toBe("");
  });

  it("toggles a chip into the field and sends it in the save payload", async () => {
    renderSettings({ workspace_root: "/proj" });
    fireEvent.click(screen.getByRole("button", { name: /\+ browser/ }));

    const input = screen.getByPlaceholderText("settings.alwaysAllowPlaceholder") as HTMLInputElement;
    expect(input.value).toBe("browser");

    // Chip flips to the active (remove) state.
    expect(screen.getByRole("button", { name: /✓ browser/ })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /settings\.saveChanges/ }));
    await waitFor(() => expect(saveMock).toHaveBeenCalledTimes(1));
    const payload = saveMock.mock.calls[0][0] as { always_allow_tools: string[] };
    expect(payload.always_allow_tools).toContain("browser");
  });

  it("parses the free-text comma list on save and allows removing chips", async () => {
    renderSettings({ workspace_root: "/proj" });
    const input = screen.getByPlaceholderText("settings.alwaysAllowPlaceholder");
    fireEvent.change(input, { target: { value: "browser, code_run , ssh" } });

    // Active chips reflect the parsed list.
    expect(screen.getByRole("button", { name: /✓ browser/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: /✓ code_run/ })).toBeTruthy();

    // Removing via chip click drops the entry.
    fireEvent.click(screen.getByRole("button", { name: /✓ code_run/ }));
    expect((screen.getByPlaceholderText("settings.alwaysAllowPlaceholder") as HTMLInputElement).value).toBe(
      "browser, ssh",
    );

    fireEvent.click(screen.getByRole("button", { name: /settings\.saveChanges/ }));
    await waitFor(() => expect(saveMock).toHaveBeenCalledTimes(1));
    const payload = saveMock.mock.calls[0][0] as { always_allow_tools: string[] };
    expect(payload.always_allow_tools).toEqual(["browser", "ssh"]);
  });
});
