// SPDX-License-Identifier: GPL-3.0-only

//! Read only the disposable windows whose random titles were issued by the runner.
use super::*;
use openskydive_platform::Recognizer;

struct Opened(Fixture, String);
impl Drop for Opened {
    fn drop(&mut self) {
        tree::close_fixture(self.0.pid, self.0.window, &self.1);
    }
}

async fn window(marker: &str) -> Opened {
    for _ in 0..80 {
        if let Some((pid, window, area)) = tree::test_window(marker)
            && area.width > 320.
            && area.height > 240.
        {
            sleep(Duration::from_millis(600)).await;
            if tree::test_window(marker) == Some((pid, window, area)) {
                return Opened(Fixture { pid, window, area }, marker.into());
            }
        }
        sleep(Duration::from_millis(200)).await;
    }
    panic!("未找到唯一测试窗口 {marker}")
}

async fn read(f: Fixture) -> (String, u64) {
    // Reading a test document does not require actionable AX controls. Use Vision
    // on this PID/window only when the application hasn't exposed the text to AX.
    let mut words = tree::fixture(f.pid, f.window, f.position().unwrap())
        .ok()
        .into_iter()
        .flat_map(|tree| tree.controls)
        .map(|c| c.name)
        .collect::<Vec<_>>()
        .join("\n");
    let jpeg = capture::fixture(
        f.pid,
        f.window,
        (f.area.width * 1.6) as usize,
        (f.area.height * 1.6) as usize,
    )
    .await
    .unwrap();
    words.push('\n');
    words.push_str(&crate::vision::Vision.recognize(&jpeg).unwrap());
    (words, tree::window_scope(f.pid, f.window))
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires Finder, Numbers, Chrome and a temporary profile from make eval-apps"]
async fn cross_window() {
    let dir = PathBuf::from(std::env::var_os("OSD_APPS_DIR").unwrap());
    let marker = dir.file_name().unwrap().to_str().unwrap();
    assert!(marker.starts_with("OSDRun") && marker.len() >= 12);
    let folder = format!("Inbox{marker}");
    let workbook = format!("Table{marker}");
    let browser = format!("Form{marker}");
    let open = |app: &str, file: PathBuf| {
        assert!(
            std::process::Command::new("/usr/bin/open")
                .args(["-a", app])
                .arg(file)
                .status()
                .unwrap()
                .success()
        );
    };
    open("Finder", dir.join(&folder));
    let finder = window(&folder).await;
    let (files, first) = read(finder.0).await;
    assert!(files.contains(&workbook), "Finder 未显示测试表格");
    println!("PASS Finder located workbook");
    open("Numbers", dir.join(folder).join(format!("{workbook}.csv")));
    let numbers = window(&workbook).await;
    // The title can arrive before Numbers finishes importing a CSV. Vision may also
    // recognize both columns as a single line. Keep the match exact at word boundaries.
    let (matches, second) = timeout(Duration::from_secs(12), async {
        loop {
            let (data, scope) = read(numbers.0).await;
            assert_ne!(first, scope);
            let found = ["NORTH", "SOUTH", "EAST", "WEST"]
                .into_iter()
                .filter(|name| {
                    data.split(|c: char| !c.is_alphanumeric())
                        .any(|word| word.eq_ignore_ascii_case(name))
                })
                .collect::<Vec<_>>();
            assert!(found.len() <= 1, "表格方向不唯一");
            if found.len() == 1 {
                return (found, scope);
            }
            sleep(Duration::from_millis(500)).await;
        }
    })
    .await
    .expect("未从 Numbers 测试表格中读到方向");
    println!("PASS Numbers read one target");
    println!("OPEN_BROWSER");
    let chrome = window(&browser).await;
    let fixture = chrome.0;
    let tree = fixture.window(fixture.position().unwrap()).unwrap();
    assert!(tree.scope.is_some_and(|id| id != first && id != second));
    assert_eq!(
        tree.controls.iter().filter(|c| c.checked == Some(false)).count(),
        4,
        "Chrome 复选框不可读"
    );
    let task = format!("只勾选{}。", matches[0]);
    let mut row = trial(fixture, 0, &json!({"task":task,"id":"apps","controls":4})).await;
    let tree = fixture.window(fixture.position().unwrap()).unwrap();
    let selected = tree
        .controls
        .iter()
        .filter(|c| c.checked == Some(true))
        .map(|c| c.name.as_str())
        .collect::<Vec<_>>();
    row["selected"] = json!(selected);
    println!("APPS_ROW {row}");
    assert!(row["error"].is_null());
    assert_eq!(selected, matches);
}
