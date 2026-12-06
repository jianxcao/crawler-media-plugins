import type {
  OptionView,
  PluginHostSDK,
  Receipt,
} from "@crawler-media/plugin-ui-sdk";

export type ReceiptTone = "ok" | "warn" | "danger" | "neutral";

export type CheckinSiteOption = OptionView & {
  maintenance_via?: "http" | "browser";
};

export function checkinModeLabel(site: CheckinSiteOption | undefined): string {
  return site?.maintenance_via === "browser" ? "浏览器 CDP" : "HTTP";
}

export function checkinModeTone(site: CheckinSiteOption | undefined): ReceiptTone {
  return site?.maintenance_via === "browser" ? "ok" : "neutral";
}

export function receiptTone(state: Receipt["state"]): ReceiptTone {
  switch (state) {
    case "completed":
    case "already-completed":
      return "ok";
    case "auth-expired":
    case "challenge":
      return "warn";
    case "failed":
      return "danger";
    default:
      return "neutral";
  }
}

export function receiptLabel(state: Receipt["state"]): string {
  switch (state) {
    case "completed":
      return "签到成功";
    case "already-completed":
      return "今日已签";
    case "auth-expired":
      return "会话失效";
    case "challenge":
      return "需人机校验";
    case "failed":
      return "签到失败";
    default:
      return "待确认";
  }
}

export function formatIsoShort(iso: string): string {
  if (!iso) return "-";
  return iso.replace("T", " ").replace("Z", " UTC").slice(0, 19);
}

export async function loadCheckinContext(
  host: PluginHostSDK,
  selectedSiteId?: string,
): Promise<{
  sites: CheckinSiteOption[];
  activeSiteId: string;
  receipts: Receipt[];
}> {
  const sitePage = await host.catalogs.list("sites", { limit: 100 });
  const sites = sitePage.items as CheckinSiteOption[];
  const activeSiteId =
    selectedSiteId && sites.some((s) => s.id === selectedSiteId)
      ? selectedSiteId
      : (sites[0]?.id ?? "");

  if (!activeSiteId) {
    return { sites, activeSiteId: "", receipts: [] };
  }

  const receiptPage = await host.query("checkin.receipts", {
    site_id: activeSiteId,
    limit: 30,
  });

  return {
    sites,
    activeSiteId,
    receipts: receiptPage.items,
  };
}
