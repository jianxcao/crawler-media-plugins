import "./style.css";

import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import CheckinPage from "./Page";

export default function CheckinApp(props: PluginSurfaceProps) {
  return <CheckinPage {...props} />;
}
