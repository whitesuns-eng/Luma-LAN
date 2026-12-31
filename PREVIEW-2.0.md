# Luma LAN 2.0 Preview

Windows x64, Russian interface. Extract the full ZIP to a separate directory and exit the old client from its tray first. Back up your LumaLAN profile before trying a preview. This build uses the same profile location. Returning to a lower stable version requires manual installation.

## Connection Center
Connect to a room and choose **••• → Центр связи**. Choose a player and a window from one minute to one hour. Select a chart point or an event for UTC timing. **Проверка** observes 30 seconds of existing traffic. Save one check for comparison while the panel stays open. Results describe the tunnel, not game server reachability. **Пути** shows the active path and reserves. Developer mode adds echo, fragment budget and relay order.

The score is a heuristic based on P95, jitter, control probe loss and missing active paths. Sampling is about once per second. Shorter events may be missed. Loss is an average of rolling probe loss, not a game packet count. Traffic and local drops are room totals. Charts stay in memory for up to 32 peers per room. Clipboard reports omit names and IP addresses. With recording enabled, the existing protected profile also stores smoothed quality estimates by device. No external telemetry is sent by this feature.

## Transport
Public relay preferences are rechecked every 15 minutes. A healthy relay stays connected. Prior connection scores provide a bounded penalty, never an access decision. Fragment size follows the transport budget, reducing immediately and growing gradually. FEC reacts to successive missing probes. Existing packet formats are unchanged.

The paths diagram shows only links visible on this computer. Select a node to inspect it. Switch between RTT, jitter and probe loss above the chart. When recording and RTSS data are available, the timeline and CSV include local FPS. Simultaneous changes do not establish causality.
