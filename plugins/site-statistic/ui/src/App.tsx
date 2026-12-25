import "./style.css";

import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";

import SiteStatisticPage from "./Page";

export default function SiteStatisticApp(props: PluginSurfaceProps) {
  return <SiteStatisticPage {...props} />;
}
