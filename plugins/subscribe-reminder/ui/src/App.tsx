import "./style.css";

import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";

import SubscribeReminderPage from "./Page";

export default function SubscribeReminderApp(props: PluginSurfaceProps) {
  return <SubscribeReminderPage {...props} />;
}
