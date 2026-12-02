# Quy trình giữ chất lượng video (nét, không cháy, không nhiễu)

Viết ngày 2026-12-02, sau khi so cùng một frame của RankLuong giữa app, CapCut và ảnh tham chiếu do ffmpeg tone-map. Mỗi khâu dưới đây đều đã đo, không đoán.

## Chuỗi xử lý và chỗ từng làm mất chất lượng

| Khâu | Trạng thái | Ghi chú |
|---|---|---|
| Quay (iPhone) | Quyết định nhiều nhất | Xem "Quay" bên dưới. Thiếu sáng thì sinh noise, sau đó sharpen và TikTok làm noise vỡ ra |
| File nguồn | Tốt | `IMG_*.MOV` là bản gốc 4K HEVC 10-bit HLG 52 Mbps. Đừng chép qua Zalo hay Messenger vì chúng nén lại |
| Decode và thu nhỏ 4K→1080 | Tốt | Đo được độ sắc cạnh của app (63) cao hơn CapCut (58), nhiễu thấp hơn |
| **HDR→SDR** | **Đã sửa** (`4ccef923`) | Trước đây trắng tham chiếu HDR bị đặt bằng trắng tối đa, nên 18% pixel bị cháy, ren trắng và vải trắng mất chi tiết. Giờ dùng BT.2446 Method A: dưới 1% pixel cháy, gần với CapCut (0,5%) |
| Phụ đề, logo trên timeline HDR | **Đã sửa** | Khi đầu ra là SDR, frame được ghép như timeline SDR, nên chữ giữ trắng 100% |
| Grade | **Đã sửa** (GEMINI.md) | Grade cũ cộng `concat.sharpen` làm nhiễu tăng 40–50% và tạo viền quanh mặt |
| Nhiễu khi quay tối | Có `concat.video-denoise` | Strength 30–50 |
| Encode | Tốt | NVENC, crf 14–16. CapCut cũng chỉ khoảng 17 Mbps H.264 Main |
| Upload | Bật "Upload HD" | TikTok luôn nén lại, nên bitrate upload cao hơn không giúp gì thêm |

## Quay
- **4K · 30 fps · HEVC · ống 1x.** Quay trong nhà dưới đèn điện 50 Hz thì dùng **25 fps** để tránh nhấp nháy. Chỉ dùng 60 fps cho cảnh chuyển động nhanh.
- Ánh sáng là quan trọng nhất: thêm đèn LED chiếu vào mặt, hoặc quay gần cửa sổ.
- Trong tối, tránh ống 0.5x và 3x vì cảm biến nhỏ nên nhiều noise. Tắt Action mode và Cinematic mode.
- Khoá AE/AF vào mặt người. Đừng quay tối với ý định kéo sáng sau.
- ProRes không cần cho video TikTok. Trên máy 128 GB, ProRes chỉ có 1080p nên còn kém hơn HEVC 4K thu nhỏ về.

## Dựng
- Mỗi clip chỉ dùng **một** `concat.adjust`, rồi chạy **rule tự cân bằng màu** trong GEMINI.md mục 12. Rule đo các chỉ số YAVG, YHIGH, YLOW, SATAVG và U/V.
- **Không bao giờ** thêm `concat.sharpen`, và sharpen trong adjust tối đa 8.
- Saturation luôn dương và dưới 10.
- Clip quay tối thì thêm `concat.video-denoise` (30–50) và đặt sharpen về 0.

## Xuất
- **Mặc định HDR:** 1080×1920, fps của timeline, HEVC Main 10 HLG (`codec hevc, crf 16, preset slow, tenBit, hdr`). Sau đó ffmpeg copy luồng hình (`-c:v copy`) và chuẩn hoá âm thanh về −14 LUFS.
- **SDR khi được yêu cầu:** H.264 BT.709, khoảng 20 Mbps (60 fps) hoặc 12 Mbps (30 fps). Với bản build từ `4ccef923` trở đi, SDR không còn cháy vùng sáng.
- Đăng thử ở chế độ riêng tư, xem trên điện thoại rồi mới đăng thật.

## Cách đo khi nghi ngờ chất lượng
1. Lấy **cùng một frame** từ file gốc (ffmpeg tone-map làm tham chiếu), từ bản app và từ bản so sánh (ví dụ CapCut).
2. Đo trên ảnh 1080×1920 các chỉ số sau. Trong ngoặc là mức của ảnh tham chiếu và của CapCut ở frame RankLuong:
   - Độ sáng trung bình (149 / 118)
   - Vùng sáng, phân vị 90% (213 / 191)
   - Tỉ lệ pixel cháy ≥ 250 (< 1%)
   - Độ sắc cạnh (52–58)
   - Nhiễu, đo bằng MAD của Laplacian (0,5–0,7)
3. Crop vùng mặt và vùng vải trắng để xem bằng mắt. Chi tiết trắng (ren, áo) là chỗ thấy cháy rõ nhất.
