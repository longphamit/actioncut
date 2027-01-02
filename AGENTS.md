# ActionCut: bản mô tả cho người và agent cùng xây dựng

Đọc file này trước khi sửa code. Cách dùng phần mềm nằm ở `README.md`.

## Mục tiêu

Phần mềm edit video hậu kỳ cho footage DJI Osmo Action 5 Pro, chạy ngay trên máy Windows và MacBook. Hai cách điều khiển ngang hàng nhau:

1. **Agent** (Claude, Codex, Gemini...) edit qua MCP: ứng dụng của agent mở `actioncut-mcp`, file này bật `actioncut mcp --engine` khi cần.
2. **Người** kéo thả trong cửa sổ: `actioncut-app`.

Cả hai sửa cùng một project. Tính năng mới nên dùng được từ cả hai phía.

## Quy tắc của chủ dự án

- Tự viết bằng Rust. Phần mềm nguồn mở (FilmCraft, Shotcut, MLT...) chỉ để đọc tham khảo, không chép code. Nếu làm theo thuật toán của ai, ghi vào `NOTICE`.
- FFmpeg chỉ giải mã và nén. Timeline, ghép hình, màu, LUT, chữ và trộn tiếng là code của mình. FFmpeg được gọi như chương trình riêng, không liên kết vào.
- Chạy trên máy người dùng, không gửi video đi đâu. Không bao giờ ghi vào file gốc.
- Người dùng Windows nhận một file `.exe` cài đặt, không phải cài tay từng phần.
- Chữ trong cửa sổ, bộ cài và README là tiếng Việt. Comment trong code và mô tả công cụ MCP là tiếng Anh.

## Build và test

Cần [Rust](https://rustup.rs) bản mới (edition 2024) và FFmpeg có `ffmpeg`, `ffprobe`. ActionCut tìm FFmpeg theo thứ tự: biến `ACTIONCUT_FFMPEG_DIR`, thư mục của file exe, `PATH`, rồi vài chỗ cài quen thuộc.

```powershell
# Windows: dùng luôn FFmpeg của bản ActionCut đã cài
$env:ACTIONCUT_FFMPEG_DIR = "$env:LOCALAPPDATA\Programs\ActionCut"
cargo test
cargo run --bin actioncut-app                             # cửa sổ
cargo run --bin actioncut-app -- D:\video-thu D:\project-thu   # cửa sổ với thư mục thử
cargo run --bin actioncut -- selftest                     # làm và xuất một video nhỏ
```

- Trên Windows, Rust cần Visual Studio Build Tools (C++) hoặc toolchain `x86_64-pc-windows-gnu`.
- Trên Linux, cửa sổ cần thêm `libasound2-dev`.
- Chỉ build phần dòng lệnh và MCP: thêm `--no-default-features`.
- Test tự tạo video mẫu bằng FFmpeg, không cần footage thật.

**Bộ cài Windows:** cài NSIS, gom `actioncut.exe`, `actioncut-mcp.exe`, `actioncut-app.exe` (bản `--release`), `ffmpeg.exe`, `ffprobe.exe`, `NOTICE`, `README.md`, `FFMPEG.txt` và thư mục `kho` vào một thư mục, rồi chạy:
`makensis -DBIN=<thư mục đó> -DOUT=<ActionCut-Setup.exe> packaging/installer.nsi`.
`FFMPEG.txt` ghi phiên bản, giấy phép GPL và nơi lấy mã nguồn FFmpeg; phải đi kèm khi phát hành. Khi tăng phiên bản, sửa ở `Cargo.toml`, `packaging/installer.nsi` và `packaging/manifest.json`.
Chỉ để một bộ cài hiện hành ở `D:\actioncut\ActionCut-Setup.exe`; những lần build sau cập nhật file này, không tạo thêm bộ cài với tên khác trong thư mục project. Giữ bản cũ có thể khôi phục khi cần.

**Bản macOS:** `.github/workflows/macos.yml` build trên máy Mac của GitHub, gộp chip Apple và Intel vào một `.dmg`, để trong release nháp. Chạy khi push nhánh `claude/**` có đổi file trong `packaging/macos/`, hoặc bấm tay khi file workflow đã có trên `main`. FFmpeg được build từ mã nguồn, phiên bản ghi ở `packaging/macos/versions.sh`. App chỉ ký ad hoc, chưa có tài khoản Apple Developer.

## Kiến trúc

```
agent --MCP--> actioncut-mcp --(chỉ khi có việc)--> mcp.rs --+
                                                             +--> model.rs (project.json) --> render.rs + audio.rs --> FFmpeg --> MP4
người --> app/, edit.rs -------------------------------------+
```

| File | Việc |
|---|---|
| `src/model.rs` | Kiểu dữ liệu project, xếp timeline (`layout`), lưu, khoá file, undo/redo (`Store`), đọc SRT |
| `src/plan.rs`, `src/plan.md` | Đọc và kiểm tra file kế hoạch JSON, lưu thành project mới; bản mô tả mẫu cho AI |
| `src/render.rs` | Giải mã, khung hình, chuyển cảnh, lớp trên, chữ, xuất MP4 (`Renderer`, `export`) |
| `src/audio.rs` | Trộn tiếng 48 kHz, hạ nhạc khi có tiếng, limiter, chuẩn âm lượng |
| `src/grade.rs` | LUT 3D `.cube` và chỉnh màu trên RGB 16-bit |
| `src/looks.rs` | Bảng bộ lọc: tên, thông số, hợp với cảnh nào. Thêm bộ lọc chỉ cần thêm một dòng; đừng đổi mã hay số của bộ đã phát hành |
| `src/detail.rs` | Giảm nhiễu, làm nét |
| `src/measure.rs` | Đo màu, độ sáng, độ nét, nhiễu; ước lượng cân bằng trắng |
| `src/text.rs` | Vẽ chữ |
| `src/look.rs` | Ảnh tổng hợp và phân tích clip cho agent xem, ảnh thu nhỏ |
| `src/media.rs`, `src/ff.rs` | Đọc thông tin file, tìm proxy `.LRF`; tìm và chạy FFmpeg |
| `src/mcp.rs` | Các công cụ MCP |
| `src/bin/actioncut-mcp.rs` | File nhỏ mà ứng dụng của agent giữ mở: trả lời lời chào và danh sách công cụ từ cache, bật engine khi có lệnh |
| `src/renders.rs` | Ghi lại từng lần xuất video (`.renders/` cạnh các project) để tiến trình khác hỏi hoặc dừng được |
| `src/activity.rs` | Nhật ký việc agent làm (`activity.jsonl` cạnh các project) để cửa sổ hiện ra |
| `src/setup.rs`, `src/main.rs` | Tự kiểm tra, đăng ký với ứng dụng Claude, dòng lệnh |
| `src/edit.rs` | Thao tác tay trên timeline, tách khỏi phần vẽ để test được |
| `src/app/` | Cửa sổ (egui): `mod.rs` khung và bảng chỉnh, `timeline.rs`, `player.rs` phát hình và tiếng, `loader.rs` việc chậm chạy nền |
| `src/stock.rs`, `kho/` | Nhãn dán và nhạc đi kèm, gọi bằng `kho:<mã>`; danh sách, nguồn và giấy phép ở `kho/kho.json` |
| `src/app/stock.rs` | Tab Kho, kéo nhãn dán trên hình |
| `src/app/theme.rs` | Màu, bo góc, khoảng cách của cửa sổ |
| `src/app/dashboard.rs` | Trang dự án, tìm và sắp xếp thẻ, đọc dữ liệu cùng ảnh bìa trên luồng nền |
| `src/app/picture.rs` | Cân trắng, độ nét, đường cong, so trước và sau trên hình |
| `src/app/activity.rs` | Tab "Hoạt động của agent" |
| `src/bin/actioncut-app.rs` | Mở cửa sổ, đổi hệ đồ hoạ khi driver lỗi |
| `packaging/replace.nsh` | Thay file đang chạy khi cài và gỡ |
| `tests/relay.rs` | Test `actioncut-mcp` với engine thật |
| `tests/pipeline.rs` | Test từ đầu đến cuối với file thật do FFmpeg tạo |

## Những điều phải giữ

- **Chỉ ghi project qua `Store::change`.** Nó khoá file, tăng `revision` và tạo một bước undo. Nếu hàm bên trong báo lỗi thì không có gì được ghi. Ghi thẳng vào `project.json` sẽ làm mất thay đổi của phía kia.
- Thời gian trong API và file là giây. Khi dựng thì đổi sang số khung hình nguyên qua `Project::frames`; đừng cộng dồn giây lẻ.
- Chuyển cảnh làm hai clip chồng lên nhau, nên timeline ngắn lại đúng bằng độ dài chuyển cảnh.
- Trường mới trong project phải có `#[serde(default)]` để project cũ vẫn mở được.
- Xem thử và bản nháp dùng `.LRF`; bản cuối luôn dùng file gốc.
- Hình xử lý ở 16-bit để giữ footage 10-bit. Đừng hạ xuống 8-bit giữa chừng.
- Các bước hình chạy theo thứ tự: giảm nhiễu, LUT, sáng/cân trắng/tương phản, vùng sáng/tối, đậm màu, đường cong, làm nét.
- Mỗi phương án JSON là một timeline trọn vẹn. Phương án đang dùng nằm trên timeline, các phương án khác nằm trong `Project::plans`, bản gốc nằm trong `Project::base`. Đổi phương án phải qua `plan::set_used`.
- Trường mới trong `model.rs` tự có trong file kế hoạch; thêm giới hạn giá trị vào `range`/`choices` của `plan.rs` và ghi vào `plan.md`.
- Trường mới của clip mà làm đổi hình thì phải thêm vào `Clip::uncorrect` và vào chỗ so sánh trong `Renderer::update`.
- MCP chỉ đọc file trong các thư mục được phép. Đường dẫn mới từ agent phải đi qua phần kiểm tra có sẵn trong `mcp.rs`.
- `actioncut mcp` và `actioncut-mcp` dùng stdout cho giao thức. Không `println!` trong phần đó.
- Mở ứng dụng của agent không được kéo theo engine. `actioncut-mcp` chỉ dùng std và serde_json, không dùng thư viện `actioncut`, để luôn nhỏ.
- Engine chỉ thoát khi không còn việc đang chạy (`Busy` trong `mcp.rs`); việc chậm phải chạy qua `blocking` để được tính là đang bận. Relay không tự gửi lại lệnh đã gửi mà chưa nhận được câu trả lời, kể cả engine thoát mã 0: lệnh có thể đã sửa project. Báo lỗi để agent đọc lại project trước khi quyết định thử lại.
- Bộ cài phải chạy được khi Claude đang mở: file `.exe` mới thêm vào thì dùng `Put` và `TakeOut` trong `replace.nsh`.
- Trong cửa sổ, việc chậm (đọc file, FFmpeg) chạy ở luồng khác. Kéo chuột chỉ sửa bản đang hiện, thả chuột mới lưu một bước.
- Trên Windows, giữ thứ tự DirectX 12, OpenGL, rồi mới Vulkan. Driver Vulkan của Intel UHD 620 (bản 2021) làm cửa sổ văng khi mở. Nhật ký ở `%APPDATA%\ActionCut\window.log`.
- Màn hình của người dùng chính là 1366x768, giao diện phải vừa cỡ đó.

## Trạng thái (29/12/2026, bản 0.3.12)

Từ 0.3.12, khi thay đổi cách dựng cho agent, cập nhật cả `mau-ke-hoach.json` và hướng dẫn `src/plan.md`. Mẫu JSON này được nhúng vào Lưu mẫu, Chép mẫu cho AI và MCP `plan_format`. Mục `_agent` ngoài cùng chỉ chứa hướng dẫn và được bỏ qua khi nhập. Nếu gửi cho bản cũ thì bỏ mục đó. Ví dụ dùng 50 fps và Điện ảnh 2 với cường độ 40% và 80%.

Đã build release và đóng gói 0.3.12, xác nhận phiên bản và đối chiếu SHA-256 sau khi chép bộ cài. Đã đọc lại JSON mẫu. Chưa chạy test, cài đặt hay mở giao diện.

Bản macOS 0.3.12 (02/01/2027): build được trên GitHub cho cả hai chip. `actioncut selftest` qua 3/3 trên máy Mac chip Apple và Intel, MCP trong app trả lời được, cửa sổ mở ra Trang chủ đúng chữ tiếng Việt. Trên Mac, cửa sổ chạy ngay trong tiến trình chính, không qua tiến trình con. Chưa chạy `cargo test` trên Mac, chưa thử kéo thả, phát tiếng, Bluetooth, kết nối Claude trên Mac thật. Nén bằng phần cứng chạy được trên chip Apple, không chạy trên máy ảo Intel nên chưa rõ với máy Intel thật.

### Bản 0.3.11

Đã build release cả ba exe, đóng gói NSIS và đối chiếu phiên bản 0.3.11 cùng SHA-256 của bộ cài sau khi chép. Chưa có thư mục kho. Qua MCP trên bản sao dự án, ảnh xem trước Điện ảnh 2 ở 0%, 50%, 100% trùng từng byte với ảnh cùng mức của 0.3.10 tại khung đã chọn. Chưa chạy test, cài đặt, xem cửa sổ hay đo tốc độ phát thực tế bản này.

Bản 0.3.11 chuyển Trang chủ sang lưới thẻ co giãn (4 cột khi còn khoảng 1300 điểm hiển thị), tìm theo tên, sắp xếp theo thời gian sửa hoặc A–Z. Đọc thông tin dự án và ảnh bìa ở luồng nền. Ảnh lấy từ đoạn nguồn đầu tiên, chưa áp màu và chữ. Bộ cài ghi rõ icon cho lối tắt chính và dùng UTF-8 có BOM để giữ đúng tiếng Việt.

Phần phát và xuất tìm đoạn bằng tìm kiếm nhị phân. Thanh timeline dùng chung một lần xếp đoạn mỗi lượt vẽ. Không còn quét hai thư mục lịch sử hoặc chép cả dự án trong bảng thông số mỗi khung. Luồng phát và trộn tiếng dùng chung bản sao của timeline đang chọn. Ảnh thu nhỏ trên timeline và trong thư viện được giới hạn 512 mục. Làm nét xử lý từng hàng ở lượt lọc dọc. Xuất video giải phóng bản trộn tiếng sau khi ghi file tạm, hàng đợi 4K giảm từ 3 khung xuống 1. Tạo dự án có khoá, xuất cùng tên dùng create_new để tránh ghi đè file tạm của tiến trình khác.

Đo qua MCP 0.3.10 trên bản sao tạm của dự án test 4 ở giây 2. Bộ lọc Điện ảnh 2 có độ bão hoà 18,7%, 23,6%, 28,5% khi đặt mức 0, 0,5 và 1. Không thay đổi thang cường độ hay thông số bộ lọc. Chưa kéo trực tiếp trên cửa sổ. Theo yêu cầu dùng MCP, không điều khiển màn hình. Chưa chạy test, chưa đo fps bản mới hoặc xuất video mới.

Đã build release trên Windows và đóng gói lại cả ba file exe bằng NSIS. Bộ cài 0.3.10 ở D:\actioncut\ActionCut-Setup.exe, đã kiểm tra phiên bản và đối chiếu SHA-256 sau khi chép. Chưa chạy bộ cài. Chưa có thư mục kho nên không kèm nhãn dán hay nhạc.

Bản 0.3.10 dùng 50 fps mặc định trong cửa sổ, MCP và bản chỉnh sửa không ghi fps. Dự án đã lưu và fps ghi rõ được giữ nguyên. Xem trước mở sẵn tối đa hai đoạn trong 3 giây tới và dựng sẵn tối đa 4 khung đầu mỗi đoạn, kể cả màu và độ nét. Mỗi dự án có thư viện và bộ đếm hoạt động chưa đọc riêng. Thanh trên dành chỗ cho Xuất video, tên dài được rút gọn, bảng phải có thêm lề và các điều khiển gọn hơn. Commit chung a119615 ghi 0.3.9 trong tiêu đề nhưng mã bên trong đã là 0.3.10.

Đã đọc qua MCP 16 khung quanh 4 chỗ cắt của dự án 5 đoạn 1080p50. Đã đọc thời lượng khung ở 6 MP4 có sẵn, so hình thu nhỏ quanh 22 lượt cắt ở 3 MP4 nhiều đoạn. Ba file đủ 1923, 1923 và 1998 khung theo timeline, không thấy đứng hình ở các mẫu này. Chưa phát liên tục bản mới, chưa xuất file mới. Người dùng dừng Computer Use và yêu cầu dùng MCP nên chưa xác nhận bố cục bằng mắt. Đã bổ sung test cho khung đầu sau chỗ cắt và fps nhưng không chạy test theo yêu cầu.

Bản 0.3.9: sửa hình khựng ở chỗ nối đoạn khi xem thử. Trước đây ffprobe, bảng màu và FFmpeg của đoạn kế chỉ mở khi vạch phát tới nơi; giờ `Renderer::look_ahead` mở sẵn ở luồng khác trước 3 giây, tối đa 2 đoạn. Đo bằng chương trình tạm trên máy người dùng với project 5 đoạn 1080p50: mỗi chỗ cắt trước khựng 250 đến 640 ms, sau thì không còn khung nào trên 90 ms ở chỗ cắt. Phát vẫn bỏ bớt khung (khoảng 1190/1400 khung ở 50 fps) vì máy vẽ không kịp. Bản xuất dựng từng khung theo thứ tự nên theo code không bị khựng kiểu này, chưa xem trên file xuất. Thư viện tách theo dự án (`Shelf` trong `window.json`), dự án mới thì trống, thư mục Video không còn tự hiện mà chỉ dùng để tìm file theo tên trong bản chỉnh sửa. Tab Hoạt động của agent chỉ hiện việc ghi rõ tên dự án đang mở; việc xem file không kèm tên dự án thì không hiện. Chưa chạy `cargo test`, chưa mở cửa sổ.

Bản 0.3.8: chọn nhiều mục trên timeline (`App::group`, `edit::carry` chỉ chép thông số vừa đổi sang các đoạn khác); đặt lại theo bản đã nhập (`Plan::origin`, `plan::reset`, MCP `reset_plan`; bản nhập trước 0.3.8 thì tìm trong lịch sử undo); bộ lọc gom vào một bảng ở `src/looks.rs`, bảng thông số tự có trong mẫu cho AI; hộp thoại đóng bằng dấu X ở góc trên. Theo ý chủ dự án chưa chạy test nào, chưa mở cửa sổ, chưa nhìn các bộ lọc mới trên footage.

Bản 0.3.7: sửa icon trên nút hiện thành ô vuông. eframe không tự bật phông biểu tượng, nên `Cargo.toml` bật `monochrome_emoji_fonts` của egui; test `every_icon_in_the_window_has_a_glyph` giữ lỗi này không quay lại. Video mà dự án dùng luôn hiện trong thư viện (`used_files`), cả cột trái cuộn được; xem chi tiết và xoá là hai icon trên từng dòng. Với người dùng, gọi file JSON là "bản chỉnh sửa". Xem chi tiết có tab Mã JSON để sửa và lưu (`plan::to_text`, `plan::replace`). Nhãn dán kéo được trên hình, có thanh Cỡ. Tab Kho (nhãn dán, nhạc) đã viết nhưng ẩn khi chưa có thư mục `kho`: chủ dự án để tính sau, chưa tải file nào. Chỉ chạy test của phần vừa sửa, chưa chạy cả bộ và chưa mở cửa sổ.

Bản 0.3.6: bản mẫu cho AI có phần Chỉnh màu, yêu cầu AI tự đo và chọn màu cho từng clip. Thêm logo (`packaging/icon.png`, `icon.ico`) cho cửa sổ, file exe (`build.rs`) và bộ cài. Thêm bảng liệt kê thay đổi của từng file JSON (`plan::summary`). Nút thêm file ghi rõ "Thêm video, ảnh, nhạc". Dùng được ảnh jpg, png, webp, bmp làm clip hoặc lớp trên (`MediaInfo::still`, mặc định 5 giây; ảnh trong suốt đi qua `render::cutout`). Giao diện mới: màu theo logo, bo góc, nút có biểu tượng, gom ở `src/app/theme.rs`. Đã nạp thử qua MCP một kế hoạch có ảnh jpg xoay dọc và PNG nửa trong suốt, hình xem trước đúng. Chưa chạy `cargo test`, chưa mở cửa sổ xem giao diện mới.

Bản 0.3.5: tích một file JSON thì thay cả timeline và thông số, bỏ tích thì về bản gốc (0.3.4 nối thêm vào sau timeline). Project từ 0.3.4 được chuyển khi mở (`plan::upgrade`). Đã thử `use_plan` trên bản sao một project thật từ 0.3.4: tích ra 8 clip có màu, bỏ tích về video gốc. Chưa chạy `cargo test`, chưa bấm thử trong cửa sổ, chưa có test cho phần này.

Bản 0.3.4: một dự án giữ nhiều file JSON (`Project::plans`), mỗi file là một phương án, chỉ một file được dùng một lúc; bỏ video khỏi thư viện; sửa chép ra ngoài cửa sổ (thiếu feature `clipboard` của eframe); nút Lưu mẫu. Theo ý chủ dự án chưa chạy test và chưa bấm thử; phần đổi phương án chưa có test.

Bản 0.3.3: tạo project trùng tên (kể cả tên của dự án đã xoá) thì tự thêm số, và lỗi hiện ngay trong bảng Project mới. `cargo test` qua 45 test trên Windows; chưa bấm thử trong cửa sổ.

Bản 0.3.2: nhập file kế hoạch JSON (nút Nhập JSON, kéo thả, "Chép mẫu cho AI"; MCP `plan_format`, `import_plan`). Trên Windows, `cargo test` qua 45 test, gồm nạp kế hoạch rồi xuất bản nháp với video giả lập. Chưa mở cửa sổ để bấm thử theo yêu cầu chủ dự án, chưa thử với kế hoạch do AI viết từ footage thật.

Đang thử nghiệm tìm thiết bị DJI/Osmo qua Bluetooth trên Windows và macOS, trong thư viện và MCP `discover_cameras`. Chỉ nhận diện theo tên quảng bá; chưa ghép đôi, kết nối Wi-Fi hay tải file, chưa thử với camera thật. Không coi kết quả quét là xác nhận tương thích. Trên Windows, `cargo test` qua 43 test; chưa mở thử cửa sổ theo yêu cầu chủ dự án, chưa build bộ cài cho phần thử nghiệm này, chưa thử trên macOS.

Bản 0.3.1: đã chạy toàn bộ `cargo test` trên Windows với FFmpeg cài sẵn: 42 test qua, gồm relay, tự tắt khi rảnh và xuất tiếp khi agent đóng. Bản release build thành công và `actioncut selftest` qua 3/3. Đã thử riêng macro cài đặt trong thư mục tạm với 5 file giả lập đang chạy: thay được file mới mà tiến trình cũ vẫn chạy. Chưa chạy bộ cài thật lên bản cài của người dùng trong lượt này. Relay báo kết quả không chắc chắn thay vì tự lặp lệnh đã gửi khi engine đóng trước khi câu trả lời đến.

Nhánh dashboard: đã thêm trang dự án, xoá mềm và chọn tỷ lệ theo video đầu tiên / 16:9 / 9:16; đã chạy test phần lõi và pipeline FFmpeg trên Windows. Chưa thử footage Action 4 thật hay thao tác đầy đủ trên cửa sổ mới.

Nhánh bộ lọc: thêm bộ lọc màu có cường độ riêng, chỉnh clip tại vị trí phát và chọn độ phân giải bản xuất; đã chạy test phần lõi và pipeline FFmpeg trên Windows. Chưa thử giao diện mới theo yêu cầu người dùng và chưa thử trên footage Action 4 thật.

Hộp xuất đã tách rõ chất lượng, độ phân giải và kiểu nén để tránh hiểu nhầm; thay đổi giao diện này chưa được mở thử.

Công cụ hình ảnh và nhật ký agent: đo, so sánh, cân trắng, vùng sáng/tối, đường cong, giảm nhiễu, làm nét, đọc video. Trên Windows của người dùng: `cargo test` qua 32/32; 9 lệnh MCP chạy đúng với video giả lập; cửa sổ bản release mở bằng DirectX 12 và chạy ổn hơn 20 giây. Chưa nhìn và bấm thử các nút mới trong cửa sổ, chưa thử trên footage thật.

Bộ cài 0.3.0 được đóng gói theo yêu cầu chủ dự án mà không chạy lại test hay tự kiểm tra. Code giống bản đã qua 32/32 test, chỉ đổi số phiên bản. NSIS 3.13 để đóng gói nằm ở `%USERPROFILE%\actioncut-tools\nsis`.

Đã chạy trên Windows 10 của người dùng: tự kiểm tra 3/3 (bản 0.1.0), cửa sổ 0.2.1 mở và đóng được.

Mới thử trên Linux với video giả lập: kéo thả, cắt, tách, undo, phát, xuất video từ cửa sổ.

Chưa thử: tiếng phát ra loa, footage thật từ Action 5 Pro, xuất bằng card đồ hoạ.

## Việc còn lại

- Đối chiếu mẫu lưu từ cửa sổ với MCP sau khi cài 0.3.12 và kiểm tra hai mức cường độ khi nhập bằng nguồn thật.

Ưu tiên sau rà soát 0.3.11 (đánh giá từ mã nguồn, chưa đo trên bản chạy)

- Khi kéo thông số và agent đồng thời sửa cùng clip, `save_now` thay cả mục qua `replace_item`. Cần so sánh với phiên bản bắt đầu kéo để tránh ghi mất trường khác vừa sửa trên cùng clip.
- Khi bấm phát, bộ trộn vẫn tạo cả đường tiếng. Riêng đệm stereo 48 kHz f32 cần khoảng 220 MiB cho 10 phút. Xem xét trộn theo đoạn, giữ đúng độ to, ducking và limiter.
- `Renderer::update` vẫn dựng lại lớp chữ khi chỉ thay đổi màu. Đo thời gian trên dự án có nhiều phụ đề rồi cân nhắc dùng lại lớp không đổi. Kiểm tra độ trễ lưu dự án lớn và cập nhật thư viện nhiều file.
- Xem trang dự án ở 1366×768, thử tìm, sắp xếp và xem thẻ video dọc. Kiểm tra lối tắt trên Windows Search sau khi cài, kể cả máy còn lối tắt tiếng Việt lỗi từ bản trước.

0. Hoàn thiện ghép đôi DJI, kết nối Wi-Fi, duyệt và tải file về máy; thử thật với Action 4 và Action 5 Pro trên Windows/macOS. Giữ video gốc, không gửi ra ngoài máy.

1. Khi người dùng muốn kiểm tra cửa sổ, xác nhận nút Xuất video và bảng phải ở 1366x768 với tên dài, xem bảng hoạt động, so trước/sau, cân trắng và đường cong. Đo lại phát liên tục qua điểm cắt ở 50 fps và so với MP4 mới xuất.
2. Thử kéo thả, phát tiếng và xuất video trên Windows, rồi sửa lỗi gặp phải.
3. Thử bản `.dmg` trên MacBook thật: kéo thả, phát tiếng, kết nối Claude.
4. Tự tạo phụ đề từ giọng nói, chạy trên máy.
5. Chống rung cho cảnh quay không bật RockSteady.
6. Hiện sóng âm trên timeline.
7. Xuất HDR.
8. Chọn giấy phép cho code của ActionCut (chủ dự án quyết định).

## Khi nhiều agent cùng làm

- Theo ý chủ dự án, Claude và ChatGPT làm chung một nhánh, ngay trên máy này (hiện là `codex/export-ui`). Commit phần của mình trước khi giao lại cho bên kia. Không sửa thẳng trên `main`.
- Xem `git log` và `git status` trước khi bắt đầu. Không xoá hay ghi đè thay đổi chưa commit của người khác.
- Sửa ít nhất có thể. Đừng chạy `cargo fmt` cho cả dự án, vì nó đổi hàng loạt dòng không liên quan.
- Theo ý chủ dự án (29/12/2026): không chạy lại test mỗi lần build bộ cài, chỉ build và đóng gói; ghi rõ là chưa chạy test. Lỗi vừa sửa vẫn nên có test. Thay đổi giao diện thì mở cửa sổ lên xem.
- Xong việc thì cập nhật phần Trạng thái và Việc còn lại ở trên. Ghi rõ điều gì đã thử thật, điều gì chưa.
