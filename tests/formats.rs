// SPDX-License-Identifier: AGPL-3.0-only

use std::fs;
use std::path::PathBuf;

use darash::{Index, Mode, Query, build, search, snippet};

const DOCX: &str = "504b0304140000000800000021502743db12470000007600000011000000776f72642f646f63756d656e742e786d6cb329b74ac94f2ecd4dcd2bb1b329b74aca4fa904d10520a2084494d885e717a5d8e8835820b20849a6a0283f39b5b838332f5da13831b720271545993ed8187d98a1fa48360100504b01021403140000000800000021502743db124700000076000000110000000000000000000000800100000000776f72642f646f63756d656e742e786d6c504b050600000000010001003f000000760000000000";
const ODT: &str = "504b030414000000080000002150649977d437000000570000000b000000636f6e74656e742e786d6cb3c94f4bcb4c4eb54ac94f2ecd4dcd2bd14dcecf2b01d2763625a91525560576fe05a9792e504985e2c4dc829c541b7da89c8d3e2edd00504b0102140314000000080000002150649977d437000000570000000b0000000000000000000000800100000000636f6e74656e742e786d6c504b0506000000000100010039000000600000000000";
const EPUB: &str = "504b0304140000000800000021506f61ab2c1600000014000000080000006d696d65747970654b2c28c8c94c4e2cc9cccfd34f2d284dd2aeca2c0000504b0304140000000800000021501bcbd4a2390000003e000000140000004f454250532f63686170746572312e7868746d6cb3c928c9cdb1b349ca4fa9b4b329b073cd494d2e29cacfcb4c5628284dcac94c4e2cc9cccf53284ecc2dc849b5d12fb0b3d18728d507eb0300504b01021403140000000800000021506f61ab2c16000000140000000800000000000000000000008001000000006d696d6574797065504b01021403140000000800000021501bcbd4a2390000003e00000014000000000000000000000080013c0000004f454250532f63686170746572312e7868746d6c504b0506000000000200020078000000a70000000000";
const PDF: &str = "255044462d312e350a312030206f626a0a3c3c202f54797065202f436174616c6f67202f5061676573203220302052203e3e0a656e646f626a0a322030206f626a0a3c3c202f54797065202f5061676573202f4b696473205b33203020525d202f436f756e742031202f5265736f7572636573203c3c202f466f6e74203c3c202f4631203520302052203e3e203e3e203e3e0a656e646f626a0a332030206f626a0a3c3c202f54797065202f50616765202f506172656e74203220302052202f436f6e74656e7473203420302052203e3e0a656e646f626a0a342030206f626a0a3c3c202f4c656e677468203838202f46696c746572202f466c6174654465636f6465203e3e0a73747265616d0a78da730a51d07733543034520849533037523037305008495188d608c82f2ad154d0353450d0484cca4905328d81521ac589b905405eac428897820150da04a45aa33835393f2f452127330fa830244bc1350400c2e1170a0a656e6473747265616d0a656e646f626a0a352030206f626a0a3c3c202f54797065202f466f6e74202f53756274797065202f5479706531202f42617365466f6e74202f48656c766574696361202f546f556e69636f6465203620302052203e3e0a656e646f626a0a362030206f626a0a3c3c202f4c656e677468203735202f46696c746572202f466c6174654465636f6465203e3e0a73747265616d0a78da4b4a4dcfcc4bce4d2c5030544802b3f353528b0b1293538b12f3d253156c0c0cec146cdcdcec1452f352d0e4a03a92d2a04a8d404acd5ded409a406ca00e981c4833d012002ccd24d90a656e6473747265616d0a656e646f626a0a747261696c65720a3c3c202f526f6f74203120302052203e3e0a2525454f460a";
const HTML: &str = "3c21646f63747970652068746d6c3e3c68746d6c3e3c686561643e3c7469746c653e53616d706c653c2f7469746c653e3c7374796c653e707b7d3c2f7374796c653e3c2f686561643e3c626f64793e3c703e48797065723c623e746578743c2f623e206d61726b75703c2f703e3c2f626f64793e3c2f68746d6c3e";

const SAMPLES: [(&str, &str, &str); 5] = [
    ("a.docx", DOCX, "wordprocessing"),
    ("b.odt", ODT, "opendocument"),
    ("c.epub", EPUB, "publication"),
    ("d.pdf", PDF, "portable"),
    ("e.html", HTML, "hypertext"),
];

fn decode(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
        .collect()
}

fn directory(name: &str) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(directory.join("data")).unwrap();
    directory
}

#[test]
fn finds_text_inside_documents() {
    let directory = directory("formats");
    for (name, hex, _) in SAMPLES {
        fs::write(directory.join("data").join(name), decode(hex)).unwrap();
    }
    let output = directory.join("index");

    for mode in [Mode::Files, Mode::Lines] {
        let stats = build(&directory.join("data"), &output, mode, false).unwrap();
        assert_eq!((stats.files, stats.skipped), (SAMPLES.len(), 0));
        let index = Index::open(&output).unwrap();

        for (name, _, word) in SAMPLES {
            let query = Query::parse(word).unwrap();
            let results = search(&index, &query, 10).unwrap();
            assert_eq!(results.total, 1, "{name}");
            let document = index.document(results.hits[0].document).unwrap();
            assert_eq!(document.path, name);
            let found = snippet(index.root().unwrap(), &document, &query).unwrap();
            assert!(found.text.to_lowercase().contains(word), "{name}");
        }
    }
}

#[test]
fn survives_damaged_documents() {
    let directory = directory("damaged");
    for (name, hex, _) in SAMPLES {
        let bytes = decode(hex);
        for cut in 0..32 {
            let length = bytes.len() * cut / 32;
            let path = directory.join("data").join(format!("cut{cut}-{name}"));
            fs::write(path, &bytes[..length]).unwrap();

            let mut damaged = bytes.clone();
            let at = (cut * 131 + 7) % damaged.len();
            damaged[at] ^= 0xff;
            let path = directory.join("data").join(format!("flip{cut}-{name}"));
            fs::write(path, damaged).unwrap();
        }
    }

    build(
        &directory.join("data"),
        &directory.join("index"),
        Mode::Files,
        false,
    )
    .unwrap();
}
