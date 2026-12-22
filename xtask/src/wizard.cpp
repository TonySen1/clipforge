// x86 Unicode NSIS plugin. Keep the native directory validator, edit control,
// keyboard navigation and progress events. Only the wizard presentation is custom.
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <dwmapi.h>
#include <uxtheme.h>
#include <string>
#include <vector>
#pragma comment(lib, "comctl32")
#pragma comment(lib, "dwmapi")
#pragma comment(lib, "uxtheme")
#pragma comment(lib, "user32")
#pragma comment(lib, "gdi32")
#pragma comment(lib, "advapi32")

namespace
{
enum Page
{
    Directory,
    Locked,
    Progress,
    Done
};
enum Role
{
    Secondary,
    Primary,
    Toggle
};
constexpr int MenuId = 3101, DesktopId = 3102;
int dpi;
HWND finishPage;
HFONT normal, hintFont, title;
HBRUSH surface, panel, field;
COLORREF bg, card, input, text, muted, accent, border;
bool zh;
int px(int n)
{
    return MulDiv(n, dpi, 96);
}
RECT box(int x, int y, int w, int h)
{
    return {px(x), px(y), px(x + w), px(y + h)};
}
void place(HWND w, int x, int y, int width, int height)
{
    MoveWindow(w, px(x), px(y), px(width), px(height), TRUE);
}
void rounded(HDC dc, RECT r, COLORREF fill, COLORREF edge, int radius)
{
    auto b = CreateSolidBrush(fill);
    auto p = CreatePen(PS_SOLID, 1, edge);
    auto oldB = SelectObject(dc, b), oldP = SelectObject(dc, p);
    RoundRect(dc, r.left, r.top, r.right, r.bottom, px(2 * radius), px(2 * radius));
    SelectObject(dc, oldB);
    SelectObject(dc, oldP);
    DeleteObject(b);
    DeleteObject(p);
}
LRESULT CALLBACK paintButton(HWND w, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR, DWORD_PTR role)
{
    if (msg == WM_SETCURSOR)
    {
        SetCursor(LoadCursor(nullptr, IDC_HAND));
        return TRUE;
    }
    if (msg == WM_MOUSEMOVE)
    {
        TRACKMOUSEEVENT evt{sizeof(evt), TME_LEAVE, w, 0};
        TrackMouseEvent(&evt);
    }
    if (msg == WM_MOUSEMOVE || msg == WM_MOUSELEAVE || msg == WM_SETFOCUS || msg == WM_KILLFOCUS ||
        msg == BM_SETCHECK || msg == WM_ENABLE)
        InvalidateRect(w, nullptr, FALSE);
    if (msg == WM_PAINT || msg == WM_PRINTCLIENT)
    {
        PAINTSTRUCT ps{};
        HDC dc = msg == WM_PAINT ? BeginPaint(w, &ps) : (HDC)wp;
        RECT r;
        GetClientRect(w, &r);
        FillRect(dc, &r, GetDlgCtrlID(w) <= 3 || GetParent(w) == finishPage ? surface : panel);
        bool enabled = IsWindowEnabled(w);
        POINT pt;
        GetCursorPos(&pt);
        ScreenToClient(w, &pt);
        bool hover = enabled && PtInRect(&r, pt);
        bool focused = GetFocus() == w && !(SendMessage(w, WM_QUERYUISTATE, 0, 0) & UISF_HIDEFOCUS);
        COLORREF fg = enabled ? text : muted;
        UINT flags = DT_SINGLELINE | DT_VCENTER | DT_CENTER;
        if (role == Toggle)
        {
            bool on = SendMessage(w, BM_GETCHECK, 0, 0) == BST_CHECKED;
            int cy = r.bottom / 2;
            RECT track{r.right - px(38), cy - px(11), r.right, cy + px(11)};
            rounded(dc, track, on ? accent : input, (hover || focused || on) ? accent : border, 11);
            int cx = on ? r.right - px(11) : r.right - px(27);
            RECT thumb{cx - px(8), cy - px(8), cx + px(8), cy + px(8)};
            COLORREF knob = on ? RGB(255, 255, 255) : muted;
            rounded(dc, thumb, knob, knob, 8);
            flags = DT_SINGLELINE | DT_VCENTER | DT_LEFT;
            r.right -= px(44);
            if (focused)
                fg = accent;
        }
        else
        {
            bool primary = role == Primary && enabled;
            COLORREF fill = primary ? accent : card;
            if (hover)
                fill = primary ? RGB(49, 112, 225) : input;
            if (SendMessage(w, BM_GETSTATE, 0, 0) & BST_PUSHED)
                fill = primary ? RGB(38, 93, 190) : border;
            rounded(dc, r, fill, focused ? (primary ? text : accent) : (primary ? fill : border), 6);
            if (primary)
                fg = RGB(255, 255, 255);
        }
        wchar_t label[512];
        GetWindowText(w, label, 512);
        auto prev = SelectObject(dc, normal);
        SetTextColor(dc, fg);
        SetBkMode(dc, TRANSPARENT);
        DrawText(dc, label, -1, &r, flags);
        SelectObject(dc, prev);
        if (msg == WM_PAINT)
            EndPaint(w, &ps);
        return 0;
    }
    return DefSubclassProc(w, msg, wp, lp);
}
void button(HWND w, Role role)
{
    SendMessage(w, WM_SETFONT, (WPARAM)normal, FALSE);
    SetWindowSubclass(w, paintButton, 1, role);
}
// Preserve the NSIS list (selection, keyboard, wheel and auto-follow). Clip
// the native scrollbar outside the card and map its row range to a slim thumb.
struct LogScroll
{
    int first, last, travel;
    RECT thumb;
};
LogScroll logScroll(HWND rail, HWND list)
{
    RECT r;
    GetClientRect(rail, &r);
    int count = ListView_GetItemCount(list);
    int rows = ListView_GetCountPerPage(list);
    int first = ListView_GetTopIndex(list);
    int last = max(0, count - rows);
    int height = min(r.bottom, max(px(24), MulDiv(r.bottom, rows, max(1, count))));
    int travel = r.bottom - height;
    int y = MulDiv(first, travel, max(1, last));
    return {first, last, travel, {px(5), y, px(10), y + height}};
}
LRESULT CALLBACK logRail(HWND w, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR, DWORD_PTR data)
{
    HWND list = (HWND)data;
    static int grab;
    switch (msg)
    {
    case WM_PAINT:
    case WM_PRINTCLIENT: {
        PAINTSTRUCT ps{};
        HDC dc = msg == WM_PAINT ? BeginPaint(w, &ps) : (HDC)wp;
        RECT r;
        GetClientRect(w, &r);
        FillRect(dc, &r, panel);
        auto range = logScroll(w, list);
        if (range.last > 0)
        {
            auto color = GetCapture() == w ? accent : muted;
            rounded(dc, range.thumb, color, color, 3);
        }
        if (msg == WM_PAINT)
            EndPaint(w, &ps);
        return 0;
    }
    case WM_MOUSEWHEEL:
        return SendMessage(list, msg, wp, lp);
    case WM_LBUTTONDOWN: {
        auto range = logScroll(w, list);
        int y = (short)HIWORD(lp);
        grab = y >= range.thumb.top && y < range.thumb.bottom ? y - range.thumb.top
                                                              : (range.thumb.bottom - range.thumb.top) / 2;
        SetCapture(w);
        InvalidateRect(w, nullptr, FALSE);
        [[fallthrough]];
    }
    case WM_MOUSEMOVE:
        if (GetCapture() == w)
        {
            auto range = logScroll(w, list);
            RECT item;
            if (range.travel > 0 && ListView_GetItemRect(list, 0, &item, LVIR_BOUNDS))
            {
                int y = min(range.travel, max(0, (short)HIWORD(lp) - grab));
                int target = MulDiv(y, range.last, range.travel);
                ListView_Scroll(list, 0, (target - range.first) * (item.bottom - item.top));
            }
        }
        return 0;
    case WM_LBUTTONUP:
        if (GetCapture() == w)
            ReleaseCapture();
        return 0;
    case WM_CAPTURECHANGED:
        InvalidateRect(w, nullptr, FALSE);
        return 0;
    }
    return DefSubclassProc(w, msg, wp, lp);
}
LRESULT CALLBACK logEvents(HWND list, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR, DWORD_PTR data)
{
    HWND rail = (HWND)data;
    LRESULT result = DefSubclassProc(list, msg, wp, lp);
    if (msg == WM_SHOWWINDOW)
    {
        ShowWindow(rail, wp ? SW_SHOWNA : SW_HIDE);
        ShowWindow(GetDlgItem(GetParent(list), 3201), wp ? SW_SHOWNA : SW_HIDE);
        InvalidateRect(GetParent(list), nullptr, TRUE);
    }
    if (msg == WM_PAINT || msg == WM_VSCROLL || msg == WM_MOUSEWHEEL || msg == LVM_SCROLL)
        InvalidateRect(rail, nullptr, FALSE);
    return result;
}
LRESULT CALLBACK paintSurface(HWND w, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR, DWORD_PTR page)
{
    if (msg == WM_ERASEBKGND)
    {
        RECT r;
        GetClientRect(w, &r);
        HDC dc = (HDC)wp;
        FillRect(dc, &r, surface);
        if (page == Directory)
        {
            rounded(dc, box(0, 24, 520, 90), card, border, 9);
            rounded(dc, box(15, 38, 388, 34), input, border, 6);
            rounded(dc, box(0, 151, 520, 110), card, border, 9);
            RECT line = box(16, 205, 488, 1);
            SetDCBrushColor(dc, border);
            FillRect(dc, &line, (HBRUSH)GetStockObject(DC_BRUSH));
        }
        else if (page == Locked || page == Done)
        {
            rounded(dc, box(0, 24, 520, page == Locked ? 218 : 56), card, border, 9);
        }
        else if (page == Progress)
        {
            rounded(dc, box(0, 24, 520, 94), card, border, 9);
            if (IsWindowVisible(GetDlgItem(w, 1016)))
                rounded(dc, box(0, 158, 520, 150), card, border, 9);
        }
        return TRUE;
    }
    if (msg == WM_CTLCOLORSTATIC || msg == WM_CTLCOLOREDIT || msg == WM_CTLCOLORLISTBOX)
    {
        HWND item = (HWND)lp;
        int id = GetDlgCtrlID(item);
        bool outside = page > Done || id == 3200 || id == 3201;
        bool edit = msg != WM_CTLCOLORSTATIC || id == 1019;
        HDC dc = (HDC)wp;
        SetBkColor(dc, edit ? input : (outside ? bg : card));
        SetTextColor(dc, (id == 3200 || id == 3201 || id == 3202 || id == 1023 || id == 1024) ? muted : text);
        return (LRESULT)(edit ? field : (outside ? surface : panel));
    }
    return DefSubclassProc(w, msg, wp, lp);
}
void init(HWND main)
{
    dpi = GetDpiForWindow(main);
    DWORD light = 1, size = sizeof(light);
    RegGetValue(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
                L"AppsUseLightTheme", RRF_RT_REG_DWORD, nullptr, &light, &size);
    BOOL dark = !light;
    DwmSetWindowAttribute(main, 20, &dark, sizeof(dark));
    bg = dark ? RGB(32, 32, 38) : RGB(255, 255, 255);
    card = dark ? RGB(23, 23, 27) : RGB(247, 248, 250);
    input = dark ? RGB(13, 13, 16) : RGB(255, 255, 255);
    border = dark ? RGB(50, 50, 59) : RGB(222, 225, 232);
    text = dark ? RGB(240, 240, 244) : RGB(20, 21, 24);
    muted = dark ? RGB(161, 161, 170) : RGB(82, 86, 96);
    accent = dark ? RGB(76, 141, 246) : RGB(47, 114, 222);
    surface = CreateSolidBrush(bg);
    panel = CreateSolidBrush(card);
    field = CreateSolidBrush(input);
    auto font = [](int n, int weight) {
        return CreateFont(-px(n), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, 0, 0, CLEARTYPE_QUALITY, 0,
                          zh ? L"Microsoft YaHei UI" : L"Segoe UI");
    };
    normal = font(14, 400);
    hintFont = font(12, 400);
    title = font(19, 600);
    RECT r, c;
    GetWindowRect(main, &r);
    GetClientRect(main, &c);
    int width = px(564) + r.right - r.left - c.right, height = px(394) + r.bottom - r.top - c.bottom;
    MoveWindow(main, (r.left + r.right - width) / 2, (r.top + r.bottom - height) / 2, width, height, TRUE);
    SetWindowSubclass(main, paintSurface, 1, 99);
}
HWND label(HWND page, int id, LPCWSTR caption, int y, int height = 21)
{
    bool outside = id == 3200 || id == 3201;
    auto w = CreateWindow(L"STATIC", caption, WS_VISIBLE | WS_CHILD | SS_NOPREFIX, 0, 0, 0, 0, page,
                          (HMENU)id, nullptr, nullptr);
    place(w, outside ? 0 : 16, y, outside ? 520 : 488, height);
    SendMessage(w, WM_SETFONT, (WPARAM)(outside || id == 3202 ? hintFont : normal), FALSE);
    return w;
}
void toggle(HWND page, int id, LPCWSTR caption, int y, bool checked)
{
    auto w = CreateWindow(L"BUTTON", caption, WS_VISIBLE | WS_CHILD | WS_TABSTOP | BS_AUTOCHECKBOX, 0, 0, 0,
                          0, page, (HMENU)id, nullptr, nullptr);
    place(w, 16, y, 488, 36);
    button(w, Toggle);
    SendMessage(w, BM_SETCHECK, checked ? BST_CHECKED : BST_UNCHECKED, 0);
}
} // namespace

// NSIS Unicode variables $0..$5: page HWND, page kind, language, version,
// Start menu selection and desktop selection, respectively.
#define ENTRY(name)                                                                                          \
    extern "C" __declspec(dllexport) void __cdecl name(HWND main, int len, wchar_t *vars, void *, void *)
ENTRY(Style)
{
    HWND page = (HWND)(UINT_PTR)wcstoul(vars, nullptr, 0);
    int kind = _wtoi(vars + len);
    if (!IsWindow(page) || kind < Directory || kind > Done)
        return;
    zh = _wtoi(vars + 2 * len) == 2052;
    if (!surface)
        init(main);
    for (int id : {1034, 1035, 1036, 1038, 1039, 1045, 1028, 1256})
        ShowWindow(GetDlgItem(main, id), SW_HIDE);
    auto heading = GetDlgItem(main, 1037);
    const wchar_t *cn[] = {L"安装 ClipForge", L"ClipForge 正在使用中", L"正在安装", L"安装完成"};
    const wchar_t *en[] = {L"Install ClipForge", L"Close ClipForge", L"Installing ClipForge",
                           L"Installation complete"};
    SetWindowText(heading, zh ? cn[kind] : en[kind]);
    SendMessage(heading, WM_SETFONT, (WPARAM)title, FALSE);
    place(heading, 22, 16, 380, 32);
    ShowWindow(heading, SW_SHOW);
    auto version = GetDlgItem(main, 3210);
    if (!version)
        version = CreateWindow(L"STATIC", vars + 3 * len, WS_CHILD | WS_VISIBLE | SS_RIGHT, 0, 0, 0, 0, main,
                               (HMENU)3210, nullptr, nullptr);
    SetWindowPos(version, HWND_TOP, px(405), px(24), px(137), px(22), SWP_SHOWWINDOW);
    SendMessage(version, WM_SETFONT, (WPARAM)hintFont, FALSE);
    auto next = GetDlgItem(main, 1), cancel = GetDlgItem(main, 2), back = GetDlgItem(main, 3);
    place(next, 442, 342, 100, 34);
    place(cancel, 342, 342, 90, 34);
    place(back, 22, 342, 100, 34);
    button(next, Primary);
    button(cancel, Secondary);
    button(back, Secondary);
    if (kind == Directory)
        SetWindowText(next, zh ? L"安装" : L"Install");
    if (kind == Locked)
        SetWindowText(next, zh ? L"重试" : L"Retry");
    if (kind != Locked)
        ShowWindow(back, SW_HIDE);
    if (kind == Progress || kind == Done)
    {
        ShowWindow(next, SW_HIDE);
        ShowWindow(cancel, SW_HIDE);
    }
    else
        ShowWindow(next, SW_SHOW);
    if (kind == Done)
        ShowWindow(cancel, SW_HIDE);
    else if (kind != Progress)
    {
        ShowWindow(cancel, SW_SHOW);
        SetWindowText(cancel, zh ? L"取消" : L"Cancel");
    }
    if (kind == Locked)
    {
        ShowWindow(back, SW_SHOW);
        SetWindowText(back, zh ? L"上一步" : L"Back");
    }
    place(page, 22, 60, 520, kind == Progress ? 312 : 268);
    SetWindowSubclass(page, paintSurface, 1, kind);
    if (kind == Directory)
    {
        for (int id : {1006, 1020})
            ShowWindow(GetDlgItem(page, id), SW_HIDE);
        label(page, 3200, zh ? L"安装位置" : L"Install location", 0);
        auto edit = GetDlgItem(page, 1019), browse = GetDlgItem(page, 1001);
        SetWindowLong(edit, GWL_EXSTYLE, GetWindowLong(edit, GWL_EXSTYLE) & ~WS_EX_CLIENTEDGE);
        SetWindowPos(edit, nullptr, 0, 0, 0, 0, SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED);
        place(edit, 20, 46, 378, 19);
        place(browse, 412, 39, 92, 32);
        SendMessage(edit, WM_SETFONT, (WPARAM)normal, FALSE);
        SendMessage(edit, EM_SETMARGINS, EC_LEFTMARGIN | EC_RIGHTMARGIN, MAKELPARAM(px(8), px(8)));
        PostMessage(edit, EM_SETSEL, 0, 0);
        PostMessage(edit, EM_SCROLLCARET, 0, 0);
        SetWindowText(browse, zh ? L"浏览…" : L"Browse…");
        button(browse, Secondary);
        for (int id : {1023, 1024})
        {
            auto info = GetDlgItem(page, id);
            place(info, id == 1023 ? 16 : 264, 80, 240, 23);
            SendMessage(info, WM_SETFONT, (WPARAM)hintFont, FALSE);
        }
        label(page, 3201, zh ? L"快捷方式" : L"Shortcuts", 127);
        toggle(page, MenuId, zh ? L"开始菜单" : L"Start menu", 160, vars[4 * len] == '1');
        toggle(page, DesktopId, zh ? L"桌面" : L"Desktop", 215, vars[5 * len] == '1');
    }
    else if (kind == Locked)
    {
        label(page, 3200, zh ? L"安装位置" : L"Install location", 0);
        auto path = label(page, 3203, vars + 6 * len, 41, 42);
        SetWindowLong(path, GWL_STYLE, GetWindowLong(path, GWL_STYLE) | SS_PATHELLIPSIS);
        label(page, 3202,
              zh ? L"关闭后将自动继续安装。未保存的剪辑会丢失，正在进行的导出可能中断。也可以手动退出 "
                   L"ClipForge，再点击“重试”。"
                 : L"Closing ClipForge discards unsaved edits and may interrupt exports. Setup will continue "
                   L"automatically. You can also exit the app yourself and click Retry.",
              83, 64);
        auto close = (HWND)(UINT_PTR)wcstoul(vars + 7 * len, nullptr, 0);
        place(close, 16, 149, 300, 36);
        button(close, Primary);
        label(page, 3204, L"", 194, 42);
        button(next, Secondary);
    }
    else if (kind == Progress)
    {
        label(page, 3200, zh ? L"安装进度" : L"Installation progress", 0);
        auto bar = GetDlgItem(page, 1004);
        place(bar, 16, 45, 488, 12);
        SetWindowTheme(bar, L"", L"");
        SendMessage(bar, PBM_SETBARCOLOR, 0, accent);
        SendMessage(bar, PBM_SETBKCOLOR, 0, input);
        place(GetDlgItem(page, 1006), 16, 70, 488, 40);
        SendDlgItemMessage(page, 1006, WM_SETFONT, (WPARAM)normal, FALSE);
        auto details = GetDlgItem(page, 1027);
        place(details, 0, 134, 128, 32);
        SetWindowText(details, zh ? L"显示详情" : L"Show details");
        button(details, Secondary);

        auto list = GetDlgItem(page, 1016);
        auto heading = label(page, 3201, zh ? L"安装详情" : L"Installation details", 134);
        auto rail = CreateWindow(L"STATIC", L"", WS_CHILD | SS_NOTIFY, 0, 0, 0, 0, page, (HMENU)3211, nullptr,
                                 nullptr);
        place(rail, 500, 170, 15, 126);
        SetWindowSubclass(rail, logRail, 1, (DWORD_PTR)list);
        SetWindowSubclass(list, logEvents, 1, (DWORD_PTR)rail);
        SetWindowLong(list, GWL_STYLE, GetWindowLong(list, GWL_STYLE) & ~WS_BORDER);
        SetWindowLong(list, GWL_EXSTYLE, GetWindowLong(list, GWL_EXSTYLE) & ~WS_EX_CLIENTEDGE);
        int width = px(482);
        SetWindowPos(list, nullptr, px(12), px(170), width + GetSystemMetrics(SM_CXVSCROLL), px(126),
                     SWP_NOZORDER | SWP_FRAMECHANGED);
        SetWindowRgn(list, CreateRectRgn(0, 0, width, px(126)), TRUE);
        SendMessage(list, WM_SETFONT, (WPARAM)normal, FALSE);
        ListView_SetColumnWidth(list, 0, width - 1);
        ListView_SetBkColor(list, card);
        ListView_SetTextBkColor(list, card);
        ListView_SetTextColor(list, muted);
        ListView_SetExtendedListViewStyleEx(list, LVS_EX_DOUBLEBUFFER, LVS_EX_DOUBLEBUFFER);
        bool expanded = (GetWindowLong(list, GWL_STYLE) & WS_VISIBLE) != 0;
        ShowWindow(heading, expanded ? SW_SHOWNA : SW_HIDE);
        ShowWindow(rail, expanded ? SW_SHOWNA : SW_HIDE);
    }
    else
    {
        label(page, 3200, zh ? L"安装位置" : L"Install location", 0);
        auto path = label(page, 3203, vars + 6 * len, 42, 22);
        SetWindowLong(path, GWL_STYLE, GetWindowLong(path, GWL_STYLE) | SS_PATHELLIPSIS);
        // The final page has just the path and two immediate actions.
        finishPage = page;
        auto finish = (HWND)(UINT_PTR)wcstoul(vars + 8 * len, nullptr, 0);
        auto launch = (HWND)(UINT_PTR)wcstoul(vars + 9 * len, nullptr, 0);
        place(finish, 264, 102, 90, 34);
        place(launch, 364, 102, 156, 34);
        button(finish, Secondary);
        button(launch, Primary);
        place(page, 22, 60, 520, 136);
        RECT frame, client;
        GetWindowRect(main, &frame);
        GetClientRect(main, &client);
        int shrink = client.bottom - px(216);
        MoveWindow(main, frame.left, frame.top + shrink / 2, frame.right - frame.left,
                   frame.bottom - frame.top - shrink, TRUE);
    }
    RedrawWindow(main, nullptr, nullptr, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
}

// Match the executable's file identity, not its name or window caption alone.
// Query within this desktop only and let the app process its normal WM_CLOSE.
ENTRY(CloseEditor)
{
    std::wstring path = std::wstring(vars + 6 * len) + L"\\clipforge.exe";
    auto identity = [](LPCWSTR file, BY_HANDLE_FILE_INFORMATION &info) {
        HANDLE h = CreateFile(file, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr,
                              OPEN_EXISTING, 0, nullptr);
        if (h == INVALID_HANDLE_VALUE)
            return false;
        BOOL ok = GetFileInformationByHandle(h, &info);
        CloseHandle(h);
        return ok != FALSE;
    };
    BY_HANDLE_FILE_INFORMATION expected{};
    if (!identity(path.c_str(), expected))
        return;
    std::vector<HWND> windows;
    EnumWindows(
        [](HWND w, LPARAM p) -> BOOL {
            wchar_t caption[64];
            if (IsWindowVisible(w) && GetWindowText(w, caption, 64) && !wcscmp(caption, L"ClipForge"))
                reinterpret_cast<std::vector<HWND> *>(p)->push_back(w);
            return TRUE;
        },
        (LPARAM)&windows);
    for (auto w : windows)
    {
        DWORD pid = 0;
        GetWindowThreadProcessId(w, &pid);
        HANDLE proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
        if (!proc)
            continue;
        wchar_t exe[32768];
        DWORD n = ARRAYSIZE(exe);
        BY_HANDLE_FILE_INFORMATION actual{};
        if (QueryFullProcessImageName(proc, 0, exe, &n) && !_wcsicmp(path.c_str(), exe) &&
            identity(exe, actual) && expected.dwVolumeSerialNumber == actual.dwVolumeSerialNumber &&
            expected.nFileIndexHigh == actual.nFileIndexHigh &&
            expected.nFileIndexLow == actual.nFileIndexLow)
        {
            DWORD check = 0;
            GetWindowThreadProcessId(w, &check);
            if (check == pid)
                PostMessage(w, WM_CLOSE, 0, 0);
        }
        CloseHandle(proc);
    }
}
