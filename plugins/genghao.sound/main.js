const WIDTH = 387;
const PER_PAGE = 3;

function clip(value, length) {
    let clean = "";
    for (const char of String(value || "")) {
        const code = char.codePointAt(0);
        clean += code < 32 || (code >= 127 && code <= 159) ? " " : char;
    }
    const chars = Array.from(clean.trim());
    return chars.length > length ? chars.slice(0, length - 1).join("") + "…" : chars.join("");
}

function shortName(name) {
    const text = String(name || "").trim();
    const parts = text.match(/^(.+?)\s*[(（](.+)[)）]$/);
    if (!parts) return clip(text, 14) || "播放设备";
    const generic = /^(扬声器|耳机|耳麦|数字输出|speakers?|headphones?|headset)$/i;
    return clip(generic.test(parts[1].trim()) ? parts[2] : parts[1], 14);
}

function label(text, x, y, size, fill) {
    return {text, at: [x, y], align: "center", size, weight: 400, fill};
}

function deviceNodes(device, x, caption, canSwitch) {
    const selected = device.isDefault;
    const ink = selected ? "$accent" : "$muted";
    const circle = {
        id: "device-" + device.id, circle: [x, 48, 33],
        fill: selected ? "$track" : "$card",
        stroke: selected ? "$accent" : "$track", width: selected ? 2.2 : 1.4,
        hover: {hint: clip(device.name, 40)}
    };
    if (canSwitch && !selected) {
        circle.hit = {action: "audio-" + device.id};
        circle.hover.fill = "$track";
    }
    // Outline and sound waves are decorative. The circle owns the click.
    const speaker = {
        group: [{
            path: "M-14 -4 L-10 -4 L-5 -10 L-5 10 L-10 4 L-14 4 Z M0 -4 Q4 0 0 4 M4 -8 Q11 0 4 8 M9 -12 Q19 0 9 12",
            stroke: ink, width: 1.9, cap: "round"
        }],
        translate: [x, 48]
    };
    const name = label(caption, x, 100, 11.5, selected ? "$accent" : "$text");
    name.weight = selected ? 600 : 400;
    name.max_width = 104;
    return [circle, speaker, name];
}

function button(id, title, x, width) {
    return {id, rect: [x - width / 2, 115, width, 23], r: 11, fill: "$card",
        hit: {action: id}, hover: {fill: "$track", hint: title}};
}

function render(input, step) {
    const snapshot = input.audioOutputs;
    const devices = (snapshot?.devices || []).map(device => ({...device, short: shortName(device.name)}));
    // Keep device buttons in the same positions after Windows changes the default.
    devices.sort((a, b) => a.short < b.short ? -1 : a.short > b.short ? 1 : a.id.localeCompare(b.id));
    const pages = Math.max(1, Math.ceil(devices.length / PER_PAGE));
    const saved = Number.isInteger(input.storage?.page) ? input.storage.page : 0;
    const page = Math.max(0, Math.min(pages - 1, saved + step));
    const shown = devices.slice(page * PER_PAGE, (page + 1) * PER_PAGE);
    const current = devices.find(device => device.isDefault);
    const status = {label: current ? "当前输出 · " + clip(current.name, 32) : "播放设备",
        state: snapshot?.error ? "error" : current ? "running" : "idle"};
    const nodes = [];
    let message = "";
    if (!snapshot) message = "在插件菜单中授权访问音频输出设备";
    else if (snapshot.error) message = clip(snapshot.error, 38);
    else if (!devices.length) message = "连接耳机或音箱后，点击刷新";
    for (let index = 0; index < shown.length; index++) {
        const device = shown[index];
        const duplicates = devices.filter(other => other.short === device.short);
        const baseName = input.settings?.device_names === "system" ? clip(device.name, 48) : device.short;
        const caption = duplicates.length > 1 && baseName === device.short
            ? clip(baseName, 9) + " · " + (duplicates.indexOf(device) + 1) : baseName;
        const x = WIDTH / 2 + (index - (shown.length - 1) / 2) * 112;
        nodes.push(...deviceNodes(device, x, caption, !snapshot.error));
    }
    if (message) {
        status.summary = message;
        nodes.push(label(message, WIDTH / 2, shown.length ? 155 : 63, 13, "$text"));
    }
    if (pages > 1) {
        if (page > 0) nodes.push(button("prev", "上一页", 68, 60), label("上一页", 68, 131, 12, "$muted"));
        nodes.push(label((page + 1) + " / " + pages, WIDTH / 2, 131, 12, "$muted"));
        if (page + 1 < pages) nodes.push(button("next", "下一页", 266, 60), label("下一页", 266, 131, 12, "$muted"));
    }
    nodes.push(button("refresh", "刷新设备", 347, 52), label("刷新", 347, 131, 12, "$muted"));
    return {status, canvas: {height: message && shown.length ? 167 : 141, nodes}, storage: {page}};
}

function refresh(input) { return render(input, 0); }
function action(input) {
    return render(input, input.action.id === "next" ? 1 : input.action.id === "prev" ? -1 : 0);
}
