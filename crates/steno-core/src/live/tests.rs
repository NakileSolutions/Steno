use super::post_meeting::{assign_speakers_on, reconcile_with_live, retranscribe_items};
use super::*;

fn assign_speakers(segments: &[Segment], turns: &[Turn]) -> Vec<(i64, String)> {
    assign_speakers_on(segments, turns, "them")
}

fn seg(id: i64, speaker: &str) -> Segment {
    Segment {
        id,
        meeting_id: "m".into(),
        seq: id,
        ts: String::new(),
        t0: Some(id as f64),
        t1: Some(id as f64 + 1.0),
        channel: "them".into(),
        speaker: speaker.into(),
        text: "x".into(),
        private: false,
        is_echo: false,
        request_id: None,
    }
}

#[test]
fn phrases_a_retranscrire() {
    let mut me = seg(1, "Moi");
    me.channel = "me".into();
    let them = seg(2, "Eux-1");
    let mut echo = seg(3, "Moi");
    echo.channel = "me".into();
    echo.is_echo = true;
    let mut sans_t = seg(4, "Eux");
    sans_t.t0 = None;
    let segs = vec![me, them, echo, sans_t];
    let items = retranscribe_items(&segs, true, true);
    assert_eq!(items.iter().map(|i| (i.id, i.file.as_str())).collect::<Vec<_>>(), [(1, "me.wav"), (2, "them.wav")]);
    // Présentiel : pas de them.wav, seules les phrases du micro.
    assert_eq!(retranscribe_items(&segs, true, false).len(), 1);
}

#[test]
fn presentiel_intervenants_sur_le_micro() {
    let mut a = seg(1, "Salle");
    a.channel = "me".into();
    let mut b = seg(2, "Salle");
    b.channel = "me".into();
    b.t0 = Some(10.0);
    b.t1 = Some(11.0);
    let mut aparte = seg(3, "Salle");
    aparte.channel = "me".into();
    aparte.private = true;
    let turns = vec![Turn { t0: 0.5, t1: 3.0, speaker: "S1".into() }, Turn { t0: 9.0, t1: 12.0, speaker: "S2".into() }];
    let segs = vec![a, b, aparte];
    let r = assign_speakers_on(&segs, &turns, "me");
    assert_eq!(r, vec![(1, "Eux-1".to_string()), (2, "Eux-2".to_string())]);
    // Le canal « them » (vide ici) n'est pas concerné.
    assert!(assign_speakers(&segs, &turns).is_empty());
}

#[test]
fn diarisation_finale_garde_les_etiquettes_du_direct() {
    // Direct : 1,2 → Eux-1 ; 3,4 → Eux-2 ; 5 non reconnu.
    let segs = vec![seg(1, "Eux-1"), seg(2, "Eux-1"), seg(3, "Eux-2"), seg(4, "Eux-2"), seg(5, "Eux")];
    // Hors ligne : numérotation différente et un intervenant de plus.
    let off: Vec<(i64, String)> =
        vec![(1, "Eux-2".into()), (2, "Eux-2".into()), (3, "Eux-1".into()), (4, "Eux-1".into()), (5, "Eux-3".into())];
    let r = reconcile_with_live(&segs, &off);
    assert_eq!(
        r,
        vec![
            (1, "Eux-1".to_string()),
            (2, "Eux-1".to_string()),
            (3, "Eux-2".to_string()),
            (4, "Eux-2".to_string()),
            (5, "Eux-3".to_string()),
        ]
    );
    // Sans étiquettes du direct : résultat hors ligne inchangé.
    let plain = vec![seg(1, "Eux"), seg(2, "Eux")];
    let off2: Vec<(i64, String)> = vec![(1, "Eux-1".into()), (2, "Eux-2".into())];
    assert_eq!(reconcile_with_live(&plain, &off2), off2);
}

#[test]
fn casque_par_defaut() {
    use crate::sidecar::{AudioDevice, AudioDevices};
    let dev =
        |id: &str, default: bool, transport: &str| AudioDevice { id: id.into(), name: id.into(), default, transport: transport.into() };
    let mut d = AudioDevices { inputs: vec![], outputs: vec![dev("hp", true, "builtin"), dev("airpods", false, "bluetooth")] };
    assert_eq!(headset_default(&d), None, "haut-parleurs par défaut : pas de casque");
    d.outputs = vec![dev("hp", false, "builtin"), dev("airpods", true, "bluetooth")];
    assert_eq!(headset_default(&d).as_deref(), Some("airpods"));
}

#[test]
fn attribution_des_intervenants() {
    let seg = |id, t0: f64, t1: f64| Segment {
        id,
        meeting_id: "m".into(),
        seq: id,
        ts: String::new(),
        t0: Some(t0),
        t1: Some(t1),
        channel: "them".into(),
        speaker: "Eux".into(),
        text: "x".into(),
        private: false,
        is_echo: false,
        request_id: None,
    };
    let turns = vec![
        Turn { t0: 0.0, t1: 10.0, speaker: "S7".into() },
        Turn { t0: 10.0, t1: 20.0, speaker: "S2".into() },
        Turn { t0: 20.0, t1: 30.0, speaker: "S7".into() },
    ];
    let a = assign_speakers(&[seg(1, 1.0, 4.0), seg(2, 11.0, 15.0), seg(3, 21.0, 25.0)], &turns);
    assert_eq!(a, vec![(1, "Eux-1".into()), (2, "Eux-2".into()), (3, "Eux-1".into())]);
}
