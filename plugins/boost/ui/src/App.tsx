import "./style.css";

import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import BoostPage from "./Page";

export default function BoostApp(props: PluginSurfaceProps) {
  return <BoostPage {...props} />;
}
