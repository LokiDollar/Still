// Keep the NSIS wizard, keyboard navigation, and real check boxes. Only
// customize their layout and paint, in 96 dpi design units.
#include <windows.h>
#include <commctrl.h>
#include <dwmapi.h>
#include <gdiplus.h>
#include <pluginapi.h>

using namespace Gdiplus;
extern "C" IMAGE_DOS_HEADER __ImageBase;

namespace {
enum Part { Frame, Body, Progress, Desktop, Startup, Cancel, Primary };
enum Step { Options, Installing, Ready, Failed };
Step step;
UINT dpi;
ULONG_PTR token;
Image* banner;
HICON largeIcon, smallIcon;
wchar_t footer[100], destination[1024];
const Color paper(0xff17171e), text(0xfff4f3fa), muted(0xffb7b7c5);

int px(int n) { return MulDiv(n, dpi, 96); }

void label(Graphics& g, const wchar_t* value, int size, int x, int y, int w, int h,
           Color color, bool bold = false, bool center = false) {
    Font font(bold ? L"Segoe UI Semibold" : L"Segoe UI", REAL(size), FontStyleRegular, UnitPixel);
    StringFormat format;
    format.SetFormatFlags(StringFormatFlagsNoWrap);
    format.SetAlignment(center ? StringAlignmentCenter : StringAlignmentNear);
    format.SetLineAlignment(StringAlignmentCenter);
    format.SetTrimming(StringTrimmingEllipsisPath);
    SolidBrush ink(color);
    g.DrawString(value, -1, &font, RectF(REAL(x), REAL(y), REAL(w), REAL(h)), &format, &ink);
}

void rounded(Graphics& g, const Brush& brush, int x, int y, int w, int h, int d) {
    GraphicsPath path;
    path.AddArc(x, y, d, d, 180, 90);
    path.AddArc(x+w-d, y, d, d, 270, 90);
    path.AddArc(x+w-d, y+h-d, d, d, 0, 90);
    path.AddArc(x, y+h-d, d, d, 90, 90);
    path.CloseFigure();
    g.FillPath(&brush, &path);
}

void paintPage(Graphics& g) {
    g.SetInterpolationMode(InterpolationModeHighQualityBicubic);
    g.DrawImage(banner, Rect(0, 45, 502, 119));
    label(g, L"Still Setup", 14, 50, 0, 200, 45, text, true);
    if (step != Installing) {
        Pen pen(muted, 1.5f);
        g.DrawLine(&pen, 466, 18, 475, 27);
        g.DrawLine(&pen, 466, 27, 475, 18);
    }
    const wchar_t* titles[] = {L"Install Still", L"Installing Still\u2026", L"Still is ready", L"Setup could not finish"};
    const wchar_t* descriptions[] = {
        L"Set up the recorder and FFmpeg for your Windows account.",
        L"Setting up the recorder and FFmpeg\u2026",
        L"Open Still now or find it in the Start menu.",
        L"Close Still and try again. Check that you have free disk space."
    };
    label(g, titles[step], 21, 22, 179, 455, 29, text, true);
    label(g, descriptions[step], 13, 23, 211, 456, 19, muted);
    if (step == Ready) {
        SolidBrush well(Color(0xff23232d));
        rounded(g, well, 24, 245, 454, 36, 12);
        label(g, destination, 13, 32, 245, 436, 36, text);
    }
}

void paintProgress(Graphics& g, HWND control) {
    PBRANGE range = {};
    SendMessage(control, PBM_GETRANGE, 0, reinterpret_cast<LPARAM>(&range));
    const int position = int(SendMessage(control, PBM_GETPOS, 0, 0));
    const int span = range.iHigh - range.iLow;
    const int progress = span > 0 ? MulDiv(position - range.iLow, 454, span) : 0;
    const int width = max(0, min(454, progress));

    SolidBrush track(Color(0xff30303c));
    rounded(g, track, 0, 0, 454, 10, 10);
    if (width > 0) {
        LinearGradientBrush fill(Point(0, 0), Point(454, 0),
                                 Color(0xffad95fa), Color(0xffc4aeff));
        rounded(g, fill, 0, 0, width, 10, min(width, 10));
    }
}

void paintControl(Graphics& g, HWND control, Part part, bool hover) {
    bool pressed = SendMessage(control, BM_GETSTATE, 0, 0) & BST_PUSHED;
    bool focus = GetFocus() == control &&
        !(SendMessage(control, WM_QUERYUISTATE, 0, 0) & UISF_HIDEFOCUS);
    wchar_t title[128];
    GetWindowText(control, title, ARRAYSIZE(title));
    if (part == Desktop || part == Startup) {
        bool on = SendMessage(control, BM_GETCHECK, 0, 0) == BST_CHECKED;
        Pen stroke(hover ? text : muted, 1.4f);
        if (part == Desktop) {
            g.DrawRectangle(&stroke, 2, 8, 15, 10);
            g.DrawLine(&stroke, 9, 18, 9, 21);
            g.DrawLine(&stroke, 6, 21, 12, 21);
        } else {
            g.DrawArc(&stroke, 3, 8, 13, 13, -55, 290);
            g.DrawLine(&stroke, 9, 6, 9, 14);
        }
        label(g, title, 13, 27, 0, 375, 30, text);
        SolidBrush track(on ? Color(hover ? 0xffcebaff : 0xffb99fff)
                            : Color(hover ? 0xff575764 : 0xff42424d));
        rounded(g, track, 419, 5, 34, 19, 19);
        SolidBrush thumb(on ? Color(0xff241b3d) : text);
        g.FillEllipse(&thumb, on ? 437 : 422, 8, 13, 13);
        if (focus) {
            Pen ring(Color(0xffe4d9ff));
            g.DrawEllipse(&ring, 415, 2, 41, 25);
        }
    } else {
        bool primary = part == Primary;
        Color left(primary ? 0xffc4aeff : 0xff282831), right(primary ? 0xffad95fa : 0xff282831);
        LinearGradientBrush fill(Point(0, 0), Point(105, 37), left, right);
        // Keep the outer contour fixed. Inset the face and its corner radius
        // together so the focus band stays inside the control at every DPI.
        constexpr int width = 104, height = 36, diameter = 19;
        const int inset = focus ? 2 : 0;
        if (focus) {
            SolidBrush ring(primary ? Color(0xfff7f3ff) : Color(0xffc4aeff));
            rounded(g, ring, 0, 0, width, height, diameter);
        }
        auto face = [&](const Brush& brush) {
            rounded(g, brush, inset, inset, width - 2*inset, height - 2*inset, diameter - 2*inset);
        };
        face(fill);
        if (pressed || hover) {
            SolidBrush tint(Color(pressed ? 0x29000000 : 0x1cffffff));
            face(tint);
        }
        label(g, title, 14, 0, 0, width, height, primary ? Color(0xff211932) : text, true, true);
    }
}

LRESULT CALLBACK draw(HWND wnd, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR id, DWORD_PTR data) {
    Part part = Part(id);
    if (msg == WM_NCDESTROY) RemoveWindowSubclass(wnd, draw, id);
    if (part >= Desktop && (msg == WM_SETFOCUS || msg == WM_KILLFOCUS ||
                            msg == WM_UPDATEUISTATE || msg == BM_SETSTATE)) {
        LRESULT result = DefSubclassProc(wnd, msg, wp, lp);
        InvalidateRect(wnd, nullptr, FALSE);
        return result;
    }
    if (part == Body && HIWORD(lp) < px(45) && step != Installing) {
        if (msg == WM_LBUTTONDOWN && LOWORD(lp) < px(450))
            return SendMessage(GetParent(wnd), WM_NCLBUTTONDOWN, HTCAPTION, 0);
        if (msg == WM_LBUTTONUP && LOWORD(lp) >= px(450))
            return PostMessage(GetParent(wnd), WM_CLOSE, 0, 0);
    }
    if (part >= Desktop && (msg == WM_MOUSEMOVE || msg == WM_MOUSELEAVE)) {
        bool hover = msg == WM_MOUSEMOVE;
        if (hover != bool(data)) {
            TRACKMOUSEEVENT track = {sizeof(track), TME_LEAVE, wnd, 0};
            if (hover) TrackMouseEvent(&track);
            SetWindowSubclass(wnd, draw, id, hover);
            InvalidateRect(wnd, nullptr, FALSE);
        }
    }
    if (msg == WM_ERASEBKGND) return 1;
    if (msg != WM_PAINT) return DefSubclassProc(wnd, msg, wp, lp);

    PAINTSTRUCT paint;
    HDC dc = BeginPaint(wnd, &paint);
    RECT r;
    GetClientRect(wnd, &r);
    HDC buffer = CreateCompatibleDC(dc);
    HBITMAP bitmap = CreateCompatibleBitmap(dc, r.right, r.bottom);
    HGDIOBJ old = SelectObject(buffer, bitmap);
    {
        Graphics g(buffer);
        g.Clear(paper);
        g.SetSmoothingMode(SmoothingModeAntiAlias);
        g.SetTextRenderingHint(TextRenderingHintClearTypeGridFit);
        g.ScaleTransform(dpi / 96.f, dpi / 96.f);
        if (part == Frame) label(g, footer, 12, 23, 338, 224, 37, muted);
        else if (part == Body) paintPage(g);
        else if (part == Progress) paintProgress(g, wnd);
        else paintControl(g, wnd, part, bool(data));
    }
    if (part == Body) {
        DrawIconEx(buffer, px(20), px(11), smallIcon, px(24), px(24), 0, nullptr, DI_NORMAL);
        DrawIconEx(buffer, px(45), px(77), largeIcon, px(54), px(54), 0, nullptr, DI_NORMAL);
    }
    BitBlt(dc, 0, 0, r.right, r.bottom, buffer, 0, 0, SRCCOPY);
    SelectObject(buffer, old);
    DeleteObject(bitmap);
    DeleteDC(buffer);
    EndPaint(wnd, &paint);
    return 0;
}

void place(HWND wnd, Part part, int x, int y, int w, int h) {
    SetWindowSubclass(wnd, draw, part, 0);
    MoveWindow(wnd, px(x), px(y), px(w), px(h), TRUE);
}

UINT_PTR unload(NSPIM event) {
    if (event == NSPIM_GUIUNLOAD) {
        delete banner;
        DestroyIcon(smallIcon);
        DestroyIcon(largeIcon);
        GdiplusShutdown(token);
    }
    return 0;
}
}

extern "C" __declspec(dllexport) void Page(HWND window, int string_size, LPTSTR variables,
                                         stack_t** stacktop, extra_parameters* extra) {
    EXDLL_INIT();
    step = Step(popint());
    HWND page = HWND(popintptr());
    HWND primary = GetDlgItem(window, IDOK), cancel = GetDlgItem(window, IDCANCEL);
    if (step == Options) {
        extra->RegisterPluginCallback(HMODULE(&__ImageBase), unload);
        dpi = GetDpiForWindow(window);
        GdiplusStartupInput input;
        GdiplusStartup(&token, &input, nullptr);
        wchar_t file[1024];
        popstringn(file, ARRAYSIZE(file));
        banner = new Image(file);
        popstringn(file, ARRAYSIZE(file));
        smallIcon = HICON(LoadImage(nullptr, file, IMAGE_ICON, px(24), px(24), LR_LOADFROMFILE));
        largeIcon = HICON(LoadImage(nullptr, file, IMAGE_ICON, px(54), px(54), LR_LOADFROMFILE));
        popstringn(footer, ARRAYSIZE(footer));
        popstringn(destination, ARRAYSIZE(destination));
        place(HWND(popintptr()), Desktop, 24, 240, 454, 30);
        place(HWND(popintptr()), Startup, 24, 270, 454, 30);
        SetWindowSubclass(window, draw, Frame, 0);
        SetWindowLong(window, GWL_STYLE, (GetWindowLong(window, GWL_STYLE) & ~WS_CAPTION) | WS_CLIPCHILDREN);
        SetWindowLong(window, GWL_EXSTYLE, GetWindowLong(window, GWL_EXSTYLE) & ~WS_EX_DLGMODALFRAME);
        MONITORINFO monitor = {};
        monitor.cbSize = sizeof(monitor);
        GetMonitorInfo(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &monitor);
        RECT work = monitor.rcWork;
        SetWindowPos(window, nullptr, (work.left+work.right-px(502))/2, (work.top+work.bottom-px(396))/2,
                     px(502), px(396), SWP_NOZORDER | SWP_FRAMECHANGED);
        DWORD round = 2; // DWMWCP_ROUND on Windows 11
        if (FAILED(DwmSetWindowAttribute(window, 33, &round, sizeof(round))))
            SetWindowRgn(window, CreateRoundRectRgn(0, 0, px(502)+1, px(396)+1, px(18), px(18)), TRUE);
        place(primary, Primary, 373, 338, 105, 37);
        place(cancel, Cancel, 258, 338, 105, 37);
    }
    for (HWND child = GetWindow(window, GW_CHILD); child; child = GetWindow(child, GW_HWNDNEXT)) {
        if (child != primary && child != cancel && child != page) ShowWindow(child, SW_HIDE);
    }
    if (step == Installing || step == Failed) {
        for (HWND child = GetWindow(page, GW_CHILD); child; child = GetWindow(child, GW_HWNDNEXT)) {
            // Keep the native control and its real range and position.
            // Paint it like the rest of Vista, including during extraction.
            if (step == Installing && GetDlgCtrlID(child) == 1004) {
                SetWindowLong(child, GWL_STYLE, GetWindowLong(child, GWL_STYLE) & ~WS_BORDER);
                SetWindowLong(child, GWL_EXSTYLE, GetWindowLong(child, GWL_EXSTYLE) &
                              ~(WS_EX_STATICEDGE | WS_EX_CLIENTEDGE));
                place(child, Progress, 24, 260, 454, 10);
                SetWindowPos(child, nullptr, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE |
                             SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED);
            } else ShowWindow(child, SW_HIDE);
        }
    }
    SetWindowLong(page, GWL_STYLE, GetWindowLong(page, GWL_STYLE) | WS_CLIPCHILDREN);
    place(page, Body, 0, 0, 502, 324);
    // NSIS disables Cancel on the last page. Keep the caption close
    // action available there so users can finish without launching.
    EnableWindow(cancel, step != Installing);
    if (step == Failed) {
        RemoveWindowSubclass(cancel, draw, Cancel);
        place(cancel, Primary, 373, 338, 105, 37);
    }
    ShowWindow(cancel, step == Options || step == Failed ? SW_SHOW : SW_HIDE);
    ShowWindow(primary, step == Options || step == Ready ? SW_SHOW : SW_HIDE);
    SetWindowText(primary, step == Ready ? L"Open Still" : L"Install");
    SetWindowText(cancel, step == Failed ? L"Close" : L"Cancel");
    SendMessage(window, WM_CHANGEUISTATE, MAKEWPARAM(UIS_SET, UISF_HIDEFOCUS), 0);
    InvalidateRect(window, nullptr, TRUE);
}
