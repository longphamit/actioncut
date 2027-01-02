# ActionCut

Muốn tham gia xây dựng, đọc [AGENTS.md](AGENTS.md).

Phần mềm edit video viết bằng Rust, để agent (Claude, Codex, Gemini...) điều khiển qua MCP. Làm riêng cho footage DJI Osmo Action 5 Pro. Chạy trên máy của bạn, video không rời khỏi máy, file gốc không bao giờ bị sửa.

## Cài đặt

**Windows:** chạy `ActionCut-Setup.exe`. Bộ cài có sẵn FFmpeg và tự kết nối với Claude. Mặc định đọc thư mục Videos. Cài bản mới từ 0.3.1 không cần thoát Claude; Claude dùng kết nối mới từ lần mở sau.

**Mac (chip Apple hoặc Intel, macOS 12 trở lên):** mở file `.dmg`, kéo ActionCut vào Applications, rồi dán `xattr -dr com.apple.quarantine /Applications/ActionCut.app` vào Terminal vì ứng dụng chưa đăng ký với Apple. FFmpeg đã có sẵn. Để kết nối với Claude, chạy `/Applications/ActionCut.app/Contents/MacOS/actioncut connect` rồi mở lại Claude.

**Cài dạng extension:**

1. Cài FFmpeg (dùng để giải mã và nén video):
   - Windows: mở PowerShell, chạy `winget install Gyan.FFmpeg`
   - macOS: chạy `brew install ffmpeg`
2. Mở ứng dụng Claude: Settings > Extensions > Advanced settings > Install Extension..., chọn `actioncut.mcpb`.
3. Chọn thư mục chứa video quay từ máy DJI và thư mục lưu project.
4. Khởi động lại Claude rồi hỏi: "Kiểm tra ActionCut đã sẵn sàng chưa".

Dùng với agent khác (Claude Code, Codex, Gemini CLI), khai báo MCP server dạng stdio:

```json
{ "mcpServers": { "actioncut": { "command": "/duong/dan/actioncut-mcp", "args": ["/duong/dan/thu-muc-video"] } } }
```

`actioncut-mcp` là file rất nhỏ mà ứng dụng của agent giữ mở để chờ lệnh. Phần xử lý video (`actioncut`, đặt cùng thư mục) chỉ chạy khi agent gọi công cụ, rồi tự tắt sau 30 giây không có việc. Video đang xuất vẫn chạy tới cùng, kể cả khi bạn đóng ứng dụng của agent.

Nếu kết nối bị ngắt đúng lúc đang sửa và chưa nhận được kết quả, agent sẽ nhận cảnh báo và cần đọc lại project trước khi thử lại. ActionCut không tự lặp lệnh khi không chắc lệnh đã hoàn thành hay chưa.

Tự build (cần [Rust](https://rustup.rs)): `cargo install --path . --locked`. Nếu macOS chặn file có sẵn, hãy dùng cách này.

## Quay bằng Action 5 Pro

- Giữ file `.LRF` cạnh file `.MP4` khi chép từ thẻ. ActionCut dùng nó để xem thử nhanh, còn bản cuối luôn render từ file gốc.
- Quay D-Log M thì tải LUT "D-Log M to Rec.709" từ [trang tải của DJI](https://www.dji.com/osmo-action-5-pro/downloads), đặt file `.cube` trong thư mục video.
- Muốn slow motion mượt trong video 30 fps: quay 120 fps, đặt tốc độ 0.25.

## Để AI viết kế hoạch, bạn chỉ nhập và xuất

1. Ở Trang chủ, bấm **Chép mẫu cho AI** và dán cho AI, kèm yêu cầu của bạn. Với Claude hay agent khác đã kết nối MCP thì chỉ cần nói: "Xem video này, lên kế hoạch và viết bản chỉnh sửa cho ActionCut".
2. AI xem video gốc rồi trả về một file `.json` có ghép clip, tốc độ, màu, chữ, nhạc, chuyển cảnh.
3. Bấm **Nhập bản chỉnh sửa** (hoặc kéo file vào cửa sổ), xem thử, rồi bấm **Xuất video**.

File được kiểm tra trước khi nạp. Có lỗi thì không nạp phần nào và ActionCut liệt kê mọi lỗi, bấm **Chép lỗi để gửi cho AI** để nhờ sửa. Nhập từ Trang chủ tạo một project mới, không đè project cũ; nhập trong một project đang mở thì thêm vào danh sách **Bản chỉnh sửa** của project đó. Nếu AI chỉ ghi tên file, ActionCut tìm trong thư viện, nên hãy thêm thư mục chứa video trước. Mẫu đầy đủ: [src/plan.md](src/plan.md).

**Có nhiều phương án:** chọn nhiều bản chỉnh sửa cùng lúc, hoặc nhập thêm trong Thư viện của dự án. Mỗi file là một phương án dựng. Tích một file để xem và dùng nó, file kia tự bỏ tích; cả timeline lẫn các thông số bên phải đổi theo. Bỏ tích thì về phần dựng trước khi nhập file, hoặc video gốc với thông số mặc định nếu dự án bắt đầu từ bản chỉnh sửa. Chỉnh sửa trong từng phương án được giữ lại khi đổi qua đổi lại. Nút 📊 cạnh tên mỗi file mở chi tiết: file đó cắt đoạn nào, tăng giảm màu bao nhiêu, thêm chữ, nhạc, chuyển cảnh gì. Tab **Mã JSON** ở đó cho xem và sửa trực tiếp nội dung; ActionCut kiểm tra rồi mới lưu, có lỗi thì giữ nguyên bản cũ. File trên máy không đổi. Lỡ sửa nhiều quá thì bấm **Đặt lại theo bản chỉnh sửa** ở cột phải, cho mục đang chọn hoặc cho toàn bộ. Nút 🗑 bỏ file khỏi dự án, file trên máy vẫn còn.

**Chỉnh nhiều đoạn cùng lúc:** bấm **Chọn tất cả** (Ctrl+A), hoặc kéo chuột từ chỗ trống trên timeline để khoanh vùng. Ctrl + bấm để thêm bớt từng đoạn, Shift + bấm để chọn một dãy. Đổi số nào ở cột phải thì mọi đoạn đang chọn đổi theo số đó.

Dấu × ở mỗi video bỏ video khỏi thư viện, không xoá file gốc; bấm **Thêm video, ảnh, nhạc** để đưa lại. Nếu không chép được mẫu, bấm **Lưu mẫu** để lưu thành file.

## Agent làm được gì

Tìm camera DJI qua Bluetooth đang thử nghiệm: trong thư viện mở “Camera DJI (thử nghiệm)” và bấm “Tìm camera”, hoặc agent gọi `discover_cameras`. Danh sách dựa trên tên Bluetooth, có thể bỏ sót hoặc nhận nhầm thiết bị. Tính năng này chưa ghép đôi, chưa kết nối Wi-Fi và chưa tải được video; chưa thử với camera thật. Trên macOS cần cấp quyền Bluetooth khi hệ thống yêu cầu.

| Việc | Công cụ |
|---|---|
| Xem footage | `list_media`, `view_media`, `analyze_media`, `read_video`, `measure` |
| Nạp cả kế hoạch một lần | `plan_format`, `import_plan`, `use_plan`, `reset_plan` |
| Dựng | `list_projects`, `create_project`, `get_project`, `set_project_size`, `delete_project`, `add_clips`, `edit_clips`, `white_balance`, `move_clip`, `split_clip`, `remove_items`, `undo`, `redo` |
| Thêm lớp | `add_overlay` (B-roll, hình trong hình), `add_titles`, `set_subtitles`, `add_music` |
| Kiểm tra và xuất | `preview`, `compare`, `render`, `render_status`, `cancel_render`, `status` |

`edit_clips` chỉnh được: cắt đầu đuôi, tốc độ, zoom, khung dọc/ngang, LUT, màu, vùng sáng, vùng tối, đường cong, giảm nhiễu, làm nét, bộ lọc `look` và `look_strength` (0–1), âm lượng, chuyển cảnh, fade. Có hơn hai mươi bộ lọc, gồm 8 kiểu điện ảnh; tên và thông số từng bộ nằm trong `plan_format` và trong mẫu của nút **Chép mẫu cho AI**, `none` để bỏ bộ lọc. `render` nhận thêm `resolution` (720, 1080, 1440, 2160) cho bản cuối.

## Cách hoạt động

FFmpeg chỉ giải mã và nén. Phần còn lại là Rust trong `src/`:

- `model.rs`: timeline, undo, file project JSON
- `render.rs`: ghép hình 16-bit, chuyển cảnh, zoom, xuất file
- `grade.rs`: LUT 3D và chỉnh màu
- `detail.rs`: giảm nhiễu, làm nét
- `measure.rs`: đo màu, độ nét, nhiễu
- `text.rs`: tiêu đề, phụ đề
- `audio.rs`: trộn tiếng, hạ nhạc khi có tiếng nói, chuẩn âm lượng -14 LUFS
- `look.rs`: ảnh xem thử và phân tích footage
- `mcp.rs`: các công cụ MCP
- `bin/actioncut-mcp.rs`: file nhỏ chờ lệnh, bật phần xử lý video khi cần
- `renders.rs`: ghi lại từng lần xuất video để hỏi kết quả về sau
- `activity.rs`: nhật ký việc agent làm

Chạy test: `cargo test`.

## Cửa sổ kéo thả

Mở ActionCut từ Desktop hoặc menu Start để vào **Dự án của bạn**. Mỗi thẻ hiển thị ảnh từ đoạn đầu tiên, thời lượng, số đoạn, độ phân giải và fps. Ảnh bìa lấy từ video nguồn nên chưa có màu, chữ và lớp phủ của bản dựng. Bấm ảnh hoặc tên để mở dự án. Gõ tên vào ô tìm kiếm hoặc đổi giữa **Mới sửa gần đây** và **Tên A–Z**. Cửa sổ và Claude dùng chung project trong `Videos/ActionCut`, bên nào sửa thì bên kia thấy.

- Khi tạo dự án, mặc định khung hình theo video đầu tiên đưa vào thư viện hoặc hàng Video chính. Cũng có thể chọn ngang 16:9 hoặc dọc 9:16, và đổi lại trong bảng Project.
- Trang dự án có nút Xoá và yêu cầu xác nhận. Dự án bị ẩn khỏi danh sách; file `project.deleted.json`, lịch sử và video đã xuất vẫn nằm trong thư mục dự án để có thể khôi phục thủ công. Video gốc không bị xoá. Muốn khôi phục, đóng cửa sổ và MCP của ActionCut rồi đổi `project.deleted.json` thành `project.json`.
- Bấm Thêm video, ảnh, nhạc hoặc kéo file từ máy vào thư viện; sau đó kéo xuống timeline hoặc nhấp đúp để thêm.
- Ảnh (jpg, png, webp, bmp) dùng như một clip, mặc định hiện 5 giây; kéo mép để đổi thời gian. Kéo lên hàng Lớp trên để ảnh đè lên video. Logo PNG nền trong suốt đặt ở góc phải trên, giữ phần trong suốt; đổi chỗ ở bảng bên phải.

- Kéo video từ thư viện xuống hàng Video chính, lên hàng Lớp trên, hoặc kéo nhạc xuống hàng Nhạc. Nhấp đúp để thêm vào cuối.
- Kéo hai mép để cắt, kéo thân để đổi chỗ. Ctrl + lăn chuột để phóng to timeline.
- Khi chưa chọn mục nào, bảng bên phải chỉnh clip tại vị trí phát; chọn bộ lọc Điện ảnh, Nắng ấm, Tông lạnh, Hoài cổ, Rực rỡ hoặc Đen trắng và điều chỉnh cường độ. LUT và các thanh chỉnh tay vẫn được giữ. Footage D-Log M cần LUT chuyển phù hợp trước khi áp bộ lọc.
- Khi xuất bản đầy đủ, chọn kích thước project hoặc 720p, 1080p, 1440p, 4K; tỷ lệ ngang/dọc được giữ nguyên. 1080p và H.264 là lựa chọn phổ biến cho YouTube. Phóng lớn video gốc độ phân giải thấp không tự tạo thêm chi tiết.
- Dự án mới mặc định 50 khung hình/giây, kể cả khi tạo qua MCP hoặc nhập bản chỉnh sửa không ghi `fps`. Bạn có thể chọn tốc độ khác khi tạo dự án.
- Mỗi dự án có thư viện riêng. Dự án mới bắt đầu với thư viện trống.
- Tab "Hoạt động của agent" cạnh Thư viện ghi từng việc agent làm trong dự án đang mở. Bấm vào một dòng để xem trước và sau; "Hoàn tác bước này" bỏ bước mới nhất.
- "So với gốc" đặt hình chưa chỉnh cạnh bản hiện tại, kéo vạch giữa để so. "Cân trắng" có hai cách: Tự động, hoặc Chọn điểm trắng rồi bấm vào một chỗ đáng lẽ phải trắng hay xám trên hình.
- Phím: Space phát/dừng, S tách, Delete xoá, Ctrl+Z hoàn tác, Ctrl+Y làm lại, mũi tên trái/phải đi từng khung hình.
- Video xuất ra nằm trong `Videos/ActionCut/<project>/exports`.

Trên Mac, build cửa sổ ngay trên máy Mac bằng `cargo build --release`; máy build Linux chỉ tạo được bản dòng lệnh (`--no-default-features`).

## Chưa có

Chống rung (hãy bật RockSteady trong máy quay), tự tạo phụ đề từ giọng nói, xuất HDR.
