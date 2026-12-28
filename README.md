# ActionCut

Muốn tham gia xây dựng, đọc [AGENTS.md](AGENTS.md).

Phần mềm edit video viết bằng Rust, để agent (Claude, Codex, Gemini...) điều khiển qua MCP. Làm riêng cho footage DJI Osmo Action 5 Pro. Chạy trên máy của bạn, video không rời khỏi máy, file gốc không bao giờ bị sửa.

## Cài đặt

**Windows:** chạy `ActionCut-Setup.exe`. Bộ cài có sẵn FFmpeg và tự kết nối với Claude. Mặc định đọc thư mục Videos.

**Mac, hoặc cài dạng extension:**

1. Cài FFmpeg (dùng để giải mã và nén video):
   - Windows: mở PowerShell, chạy `winget install Gyan.FFmpeg`
   - macOS: chạy `brew install ffmpeg`
2. Mở ứng dụng Claude: Settings > Extensions > Advanced settings > Install Extension..., chọn `actioncut.mcpb`.
3. Chọn thư mục chứa video quay từ máy DJI và thư mục lưu project.
4. Khởi động lại Claude rồi hỏi: "Kiểm tra ActionCut đã sẵn sàng chưa".

Dùng với agent khác (Claude Code, Codex, Gemini CLI), khai báo MCP server dạng stdio:

```json
{ "mcpServers": { "actioncut": { "command": "/duong/dan/actioncut", "args": ["mcp", "/duong/dan/thu-muc-video"] } } }
```

Tự build (cần [Rust](https://rustup.rs)): `cargo install --path . --locked`. Nếu macOS chặn file có sẵn, hãy dùng cách này.

## Quay bằng Action 5 Pro

- Giữ file `.LRF` cạnh file `.MP4` khi chép từ thẻ. ActionCut dùng nó để xem thử nhanh, còn bản cuối luôn render từ file gốc.
- Quay D-Log M thì tải LUT "D-Log M to Rec.709" từ [trang tải của DJI](https://www.dji.com/osmo-action-5-pro/downloads), đặt file `.cube` trong thư mục video.
- Muốn slow motion mượt trong video 30 fps: quay 120 fps, đặt tốc độ 0.25.

## Agent làm được gì

| Việc | Công cụ |
|---|---|
| Xem footage | `list_media`, `view_media`, `analyze_media` |
| Dựng | `create_project`, `get_project`, `add_clips`, `edit_clips`, `move_clip`, `split_clip`, `remove_items`, `undo` |
| Thêm lớp | `add_overlay` (B-roll, hình trong hình), `add_titles`, `set_subtitles`, `add_music` |
| Kiểm tra và xuất | `preview`, `render`, `render_status`, `cancel_render`, `status` |

`edit_clips` chỉnh được: cắt đầu đuôi, tốc độ, zoom, khung dọc/ngang, LUT, màu, âm lượng, chuyển cảnh, fade.

## Cách hoạt động

FFmpeg chỉ giải mã và nén. Phần còn lại là Rust trong `src/`:

- `model.rs`: timeline, undo, file project JSON
- `render.rs`: ghép hình 16-bit, chuyển cảnh, zoom, xuất file
- `grade.rs`: LUT 3D và chỉnh màu
- `text.rs`: tiêu đề, phụ đề
- `audio.rs`: trộn tiếng, hạ nhạc khi có tiếng nói, chuẩn âm lượng -14 LUFS
- `look.rs`: ảnh xem thử và phân tích footage
- `mcp.rs`: các công cụ MCP

Chạy test: `cargo test`.

## Cửa sổ kéo thả

Mở ActionCut từ Desktop hoặc menu Start. Cửa sổ và Claude dùng chung project trong `Videos/ActionCut`, bên nào sửa thì bên kia thấy.

- Kéo video từ thư viện xuống hàng Video chính, lên hàng Lớp trên, hoặc kéo nhạc xuống hàng Nhạc. Nhấp đúp để thêm vào cuối.
- Kéo hai mép để cắt, kéo thân để đổi chỗ. Ctrl + lăn chuột để phóng to timeline.
- Phím: Space phát/dừng, S tách, Delete xoá, Ctrl+Z hoàn tác, Ctrl+Y làm lại, mũi tên trái/phải đi từng khung hình.
- Video xuất ra nằm trong `Videos/ActionCut/<project>/exports`.

Trên Mac, build cửa sổ ngay trên máy Mac bằng `cargo build --release`; máy build Linux chỉ tạo được bản dòng lệnh (`--no-default-features`).

## Chưa có

Chống rung (hãy bật RockSteady trong máy quay), tự tạo phụ đề từ giọng nói, xuất HDR.
