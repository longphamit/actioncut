//! The built-in filters. One table makes the names in the window, the choices in a plan, the numbers an
//! agent reads and the grade itself, so they cannot disagree.

use crate::model::Color;
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

pub struct Look {
    pub look: ColorLook,
    pub name: &'static str,
    pub group: &'static str,
    /// What it suits.
    pub suits: &'static str,
    /// Added to the clip's own values; contrast and saturation are multiplied.
    pub color: Color,
    /// What is added to red, green and blue in the darker and in the lighter tones.
    pub dark: [f32; 3],
    pub light: [f32; 3],
    /// How far black is lifted, as on faded film.
    pub fade: f32,
}

macro_rules! looks {
    ($($group:literal { $($look:ident $name:literal $suits:literal [$e:literal, $c:literal, $s:literal, $t:literal, $g:literal, $h:literal, $d:literal] $dark:tt $light:tt $fade:literal)* })*) => {
        /// Built-in looks are independent of the clip's manual corrections and input LUT.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
        #[serde(rename_all = "snake_case")]
        pub enum ColorLook {
            #[default]
            None,
            $($($look,)*)*
        }

        pub const LOOKS: &[Look] = &[$($(Look {
            look: ColorLook::$look,
            name: $name,
            group: $group,
            suits: $suits,
            color: Color { exposure: $e, contrast: $c, saturation: $s, temperature: $t, tint: $g, highlights: $h, shadows: $d },
            dark: $dark,
            light: $light,
            fade: $fade,
        },)*)*];
    };
}

// exposure, contrast, saturation, temperature, tint, highlights, shadows; dark tones; light tones; fade.
// The first of the film looks and the five plain ones are in projects people already have: keep their numbers.
looks! {
    "Điện ảnh" {
        Cinematic "Điện ảnh 1: Dịu lạnh" "cảnh đời thường, trời râm" [-0.08, 1.20, 0.82, -0.10, 0.03, 0.0, 0.0] [0.0, 0.0, 0.0] [0.0, 0.0, 0.0] 0.0
        Cinematic2 "Điện ảnh 2: Cam và xanh" "người, đường phố, du lịch" [0.0, 1.15, 1.05, 0.05, 0.0, 0.0, 0.0] [-0.035, 0.01, 0.04] [0.04, 0.01, -0.035] 0.0
        Cinematic3 "Điện ảnh 3: Đêm xanh" "đêm, mưa, không khí bí ẩn" [-0.15, 1.18, 0.80, -0.22, -0.02, 0.0, 0.0] [-0.02, 0.0, 0.05] [0.0, 0.0, 0.0] 0.0
        Cinematic4 "Điện ảnh 4: Vàng hoàng hôn" "nắng sớm, chiều muộn" [0.02, 1.12, 1.02, 0.22, 0.03, 0.0, 0.0] [0.02, 0.0, -0.01] [0.045, 0.015, -0.04] 0.0
        Cinematic5 "Điện ảnh 5: Phim nhựa" "kể chuyện, kỷ niệm" [0.0, 1.05, 0.88, 0.06, 0.0, -0.2, 0.1] [-0.01, 0.015, 0.01] [0.03, 0.015, -0.02] 0.035
        Cinematic6 "Điện ảnh 6: Bạc màu" "thể thao, cảnh gai góc" [0.0, 1.35, 0.50, 0.0, 0.0, 0.0, 0.0] [0.0, 0.0, 0.0] [0.0, 0.0, 0.0] 0.0
        Cinematic7 "Điện ảnh 7: Ánh lục" "hầm, nhà xưởng, công nghệ" [0.0, 1.18, 0.80, -0.05, -0.16, 0.0, 0.0] [-0.02, 0.03, 0.0] [0.0, 0.0, 0.0] 0.0
        Cinematic8 "Điện ảnh 8: Kịch tính" "núi, mây, cảnh rộng" [-0.12, 1.40, 0.92, 0.0, 0.0, -0.25, 0.0] [-0.01, 0.0, 0.02] [0.0, 0.0, 0.0] 0.0
    }
    "Cảnh ngoài trời" {
        Warm "Nắng ấm" "nắng nhẹ, gia đình" [0.04, 1.08, 1.06, 0.25, 0.02, 0.0, 0.0] [0.0, 0.0, 0.0] [0.0, 0.0, 0.0] 0.0
        Cool "Tông lạnh" "mùa đông, sương, thành phố" [0.0, 1.10, 0.90, -0.25, -0.02, 0.0, 0.0] [0.0, 0.0, 0.0] [0.0, 0.0, 0.0] 0.0
        Vibrant "Rực rỡ" "lễ hội, hoa, cảnh nhiều màu" [0.03, 1.10, 1.28, 0.04, 0.0, 0.0, 0.0] [0.0, 0.0, 0.0] [0.0, 0.0, 0.0] 0.0
        Sunset "Chiều tà" "hoàng hôn, trời đỏ" [0.0, 1.06, 1.12, 0.32, 0.08, 0.0, 0.0] [0.01, -0.01, 0.03] [0.05, 0.0, -0.03] 0.0
        Ocean "Biển xanh" "biển, hồ, bầu trời" [0.0, 1.08, 1.15, -0.18, -0.03, 0.0, 0.0] [-0.02, 0.01, 0.03] [0.0, 0.0, 0.0] 0.0
        Forest "Rừng xanh" "cây cối, đường đèo" [0.0, 1.10, 1.10, -0.03, -0.10, 0.0, 0.0] [-0.01, 0.015, 0.0] [0.0, 0.0, 0.0] 0.0
        Street "Đường phố" "chạy xe, phố ban ngày" [0.0, 1.22, 0.90, 0.0, 0.0, -0.3, 0.15] [-0.015, 0.005, 0.02] [0.02, 0.005, -0.01] 0.0
        NightCity "Phố đêm" "đèn màu, chợ đêm" [0.10, 1.15, 1.20, -0.12, 0.10, -0.2, 0.0] [0.01, -0.02, 0.045] [0.02, -0.01, 0.01] 0.0
    }
    "Nhẹ nhàng" {
        Fresh "Trong trẻo" "buổi sáng, vlog" [0.12, 0.98, 1.08, -0.06, 0.0, -0.1, 0.2] [0.0, 0.0, 0.0] [0.0, 0.0, 0.0] 0.0
        Pastel "Phấn nhẹ" "quán xá, thời trang" [0.15, 0.85, 0.80, 0.0, 0.04, 0.0, 0.15] [0.0, 0.0, 0.0] [0.015, 0.0, 0.01] 0.04
        Japan "Phim Nhật" "đời thường, yên tĩnh" [0.15, 0.90, 0.85, -0.06, -0.03, 0.0, 0.2] [-0.01, 0.015, 0.02] [0.01, 0.01, 0.0] 0.025
        Skin "Da đẹp" "cận mặt, phỏng vấn" [0.10, 0.96, 0.98, 0.06, 0.04, -0.15, 0.15] [0.0, 0.0, 0.0] [0.0, 0.0, 0.0] 0.0
        Food "Món ngon" "đồ ăn, thức uống" [0.10, 1.08, 1.20, 0.12, 0.03, 0.0, 0.1] [0.0, 0.0, 0.0] [0.0, 0.0, 0.0] 0.0
    }
    "Hoài cổ và đen trắng" {
        Vintage "Hoài cổ" "kỷ niệm, phố cổ" [0.06, 0.83, 0.78, 0.16, 0.04, 0.0, 0.0] [0.0, 0.0, 0.0] [0.0, 0.0, 0.0] 0.0
        Retro "Máy phim cũ" "video kiểu thập niên 80, 90" [0.0, 0.92, 0.85, 0.20, -0.04, 0.0, 0.0] [0.01, 0.01, 0.02] [0.03, 0.02, -0.04] 0.05
        Sepia "Nâu xưa" "ảnh cũ, hồi tưởng" [0.0, 0.95, 0.0, 0.0, 0.0, 0.0, 0.0] [0.045, 0.01, -0.035] [0.04, 0.015, -0.045] 0.03
        BlackWhite "Đen trắng" "chân dung, kiến trúc" [0.0, 1.15, 0.0, 0.0, 0.0, 0.0, 0.0] [0.0, 0.0, 0.0] [0.0, 0.0, 0.0] 0.0
        BlackWhiteHard "Đen trắng đậm" "bóng đổ mạnh, kịch tính" [0.0, 1.45, 0.0, 0.0, 0.0, -0.1, 0.0] [0.0, 0.0, 0.0] [0.0, 0.0, 0.0] 0.0
        BlackWhiteSoft "Đen trắng mềm" "sương, cảnh lặng" [0.05, 0.90, 0.0, 0.0, 0.0, 0.0, 0.0] [0.0, 0.0, 0.0] [0.0, 0.0, 0.0] 0.04
    }
}

/// None for no filter.
pub fn find(look: ColorLook) -> Option<&'static Look> {
    LOOKS.iter().find(|l| l.look == look)
}

/// The filters as they are written in files, `none` first.
pub fn ids() -> &'static [&'static str] {
    static IDS: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
        let id = |l| serde_json::to_value(l).ok().and_then(|v| v.as_str().map(|s| &*s.to_string().leak())).unwrap_or("none");
        std::iter::once(ColorLook::None).chain(LOOKS.iter().map(|l| l.look)).map(id).collect()
    });
    &IDS
}

/// The numbers of every filter, for whoever writes a plan.
pub fn guide() -> String {
    let mut out = String::from(
        "\n## Các bộ lọc (`look`)\n\n\
        Mỗi bộ lọc là một bộ thông số có sẵn, cộng thêm vào `color` bạn đã đặt cho clip. Với `look_strength` là k: \
        `exposure`, `temperature`, `tint`, `highlights`, `shadows` được **cộng** thêm số trong bảng nhân k; \
        `contrast` và `saturation` được **nhân** với 1 + (số trong bảng - 1) × k. Vì vậy hãy tính cả phần này khi đặt `color`, \
        đừng chỉnh hai lần cùng một thứ.\n\n\
        Cột tông tối và tông sáng là lượng cộng vào đỏ, lục, lam ở vùng tối và vùng sáng (số dương là ngả về màu đó). \
        Cột phai là mức nâng màu đen lên cho giống phim cũ. Các cột này cũng nhân với k. Dấu - là không đổi.\n\n\
        Chọn theo nội dung và ánh sáng của cảnh. Cả video nên dùng một bộ lọc, hoặc vài bộ gần nhau.\n\n\
        | `look` | Tên trong ActionCut | Hợp với | exposure | contrast | saturation | temperature | tint | highlights | shadows | tông tối | tông sáng | phai |\n\
        |---|---|---|---|---|---|---|---|---|---|---|---|---|\n",
    );
    let number = |v: f32, usual: f32| if v == usual { "-".to_string() } else { format!("{v}") };
    let three = |v: [f32; 3]| if v == [0.0; 3] { "-".to_string() } else { format!("{}, {}, {}", v[0], v[1], v[2]) };
    for (l, id) in LOOKS.iter().zip(&ids()[1..]) {
        let c = l.color;
        let own = [(c.exposure, 0.0), (c.contrast, 1.0), (c.saturation, 1.0), (c.temperature, 0.0), (c.tint, 0.0), (c.highlights, 0.0), (c.shadows, 0.0)];
        let own: Vec<String> = own.iter().map(|(v, usual)| number(*v, *usual)).collect();
        out += &format!("| `{id}` | {} | {} | {} | {} | {} | {} |\n", l.name, l.suits, own.join(" | "), three(l.dark), three(l.light), number(l.fade, 0.0));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_filter_is_written_and_read_by_its_own_name() {
        let ids = ids();
        assert_eq!(ids.len(), LOOKS.len() + 1);
        for (l, id) in LOOKS.iter().zip(&ids[1..]) {
            assert_eq!(serde_json::from_value::<ColorLook>(serde_json::json!(id)).unwrap(), l.look);
            assert_eq!(ids.iter().filter(|x| *x == id).count(), 1);
            assert!(guide().contains(&format!("| `{id}` |")));
        }
    }
}
