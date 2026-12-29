//! The events of the halls and of the makers that the save editor completes one by one or all at once (#410): their
//! names on the page of the prize car and their labels on the disc. The labels are the ones of the achievements' sets
//! (`gt4/achievements/catalogue.txt`), in the same order; a test compares the two. The Special Condition events are in
//! `disc.rs`.

/// A hall, or the makers of a country, and its events.
pub struct Hall {
    /// Its set in the achievements' catalogue.
    pub set: &'static str,
    pub events: &'static [HallEvent],
}

pub struct HallEvent {
    /// `am_sunday_0000`; two digits before the last two make it a championship: `pr_tuning_0500`.
    pub label: &'static str,
    pub name: &'static str,
    /// Its prize car's label in the car table.
    pub prize: &'static str,
}

const fn event(label: &'static str, name: &'static str, prize: &'static str) -> HallEvent {
    HallEvent { label, name, prize }
}

#[rustfmt::skip]
pub const HALLS: [Hall; 7] = [
    Hall { set: "beginner", events: &[
        event("am_sunday_0000", "Sunday Cup", "a112_abarth_79"),
        event("am_ff_0000", "FF Challenge", "mazda6_tmv_01"),
        event("am_fr_0000", "FR Challenge", "skyline_2000gtb_67"),
        event("am_4wd_0000", "4WD Challenge", "mtr_gmv_04"),
        event("am_mr_0000", "MR Challenge", "esprit_turbo_hc_87"),
        event("am_kcar_0000", "Light-weight K-Car Cup", "ginetta_g4_64"),
        event("am_spider_0000", "Spider & Roadster", "prowler_02"),
        event("am_pickup_0000", "Sports Truck Race", "silverado_sst_02"),
    ] },
    Hall { set: "professional", events: &[
        event("pr_clubman_0000", "Clubman Cup", "mazdaspeed_6_05"),
        event("pr_tuning_0500", "Tuning Car Grand Prix", "stream_z_04"),
        event("pr_na_0000", "Race of NA Sport", "nsx_r_01"),
        event("pr_turbo_0000", "Race of Turbo Sport", "murao_rx7_03"),
        event("pr_boxer_0000", "Boxer Spirit", "ctr_87"),
        event("pr_classic_0500", "World Classics", "motor_carriage_886"),
        event("pr_compact_0500", "World Compact", "s800_rsc_68"),
        event("pr_supercar_0000", "Supercar Festival", "cizeta_v16t_94"),
        event("pr_gtworld_1000", "Gran Turismo World Championship", "ford_gt_lm_sp2_04"),
    ] },
    Hall { set: "extreme", events: &[
        event("ex_gtallstar_1000", "Gran Turismo All Stars", "mclaren_f1_gtr_long_97"),
        event("ex_dream_1000", "Dream Car Championship", "gtr_concept_lm_01"),
        event("ex_polyphony_1000", "Polyphony Digital Cup", "opera_s2000_04"),
        event("ex_wind_0001", "Like the Wind", "w12_tmv_01"),
        event("ex_formula_1500", "Formula GT World Championship", "sauber_mercedes_c9_89"),
        event("ex_real_circuit_0000", "World Circuit Tour", "r34_gtr_v_gtcolor_pc_01"),
        event("ex_premium_0000", "Premium Sports Lounge", "ford_gt_no_stripe_05"),
    ] },
    Hall { set: "endurance", events: &[
        event("en_grandvalley300_0001", "Grand Valley 300 km", "autounion_v16_typec_sl_37"),
        event("en_laguna200_0001", "Laguna Seca 200 miles", "gt40_race_69"),
        event("en_roadster4h_0001", "Roadster 4h Endurance", "rx7_lm_race_00"),
        event("en_r246_300_0001", "Tokyo R246 300 km", "fto_lm_race_00"),
        event("en_ssw150_0001", "Super Speedway 150 miles", "nsx_r_proto_lm_01"),
        event("en_nur24h_0001", "Nürburgring 24h Endurance", "formula_gran_turismo_04"),
        event("en_nur4h_0001", "Nürburgring 4h Endurance", "chaparral_2d_race_67"),
        event("en_suzuka1000_0001", "Suzuka 1000 km", "storm_v12_race_99"),
        event("en_motegi8h_0001", "Motegi 8h Endurance", "nsx_r_proto_lm_road_01"),
        event("en_tsukuba9h_0001", "Tsukuba 9h Endurance", "calsonic_skyline_gtr_gpa_93"),
        event("en_sarthe24h_0001", "Circuit de la Sarthe 24h I", "r8_race_01"),
        event("en_sarthe_old24h_0001", "Circuit de la Sarthe 24h II", "exp_speed8_03"),
        event("en_fuji1000_0001", "Fuji 1000 km", "r92cp_92"),
        event("en_infinion_alms_0001", "Infineon World Sports", "ford_gt_concept_gulf_02"),
        event("en_capitan200_0001", "El Capitan 200 miles", "minolta_toyota_88cv_89"),
        event("en_newyork200_0001", "New York 200 miles", "charger_superbee_426_hemi_71"),
    ] },
    Hall { set: "japanese", events: &[
        event("jprjapan_0500", "Japan Championship", "_350z_lm_us_02"),
        event("jprjgtc_1000", "All Japan GT Championship", "motul_pitwork_z_04"),
        event("jprjp_70_0000", "Japanese 70's Classics", "kpgc10_skyline_gtr_70"),
        event("jprjp_80_0000", "Japanese 80's Festival", "hsr2_concept_89"),
        event("jprjp_90_0000", "Japanese 90's Challenge", "nismo400r_96"),
        event("jprjp_compact_0500", "Japanese Compact Cup", "life_step_van_72"),
    ] },
    Hall { set: "american", events: &[
        event("usrusa_0500", "All American Championship", "corvette_convertible_54"),
        event("usrstar_0000", "Stars and Stripes", "camaro_race_00"),
        event("usrmuscle_0000", "Hot Rod Competition", "chevelle_ss_454_ls6_70"),
        event("usrmuscle_old_0000", "Muscle Car Competition", "roadrunner_superbird_70"),
    ] },
    Hall { set: "european", events: &[
        event("eureurope_0500", "Pan Euro Championship", "xj220_gt_race_92"),
        event("eurbritish_gt_0500", "British GT Series", "e_type_coupe_61"),
        event("eurbritish_light_0000", "British Lightweight Series", "europa_special_71"),
        event("eurdeu_touring_0500", "Deutsche Touring Car Meisterschaft", "clk_gtr_race_98"),
        event("euritaly_0000", "La Festa Italiano", "_155_v6ti_dtm_93"),
        event("eurfrench_0500", "Tous France Championnat", "_2cv_typea_54"),
        event("eureuro_classic_0500", "Europe Classic Car League", "patent_motor_wagen_886"),
        event("eureuro_hatch_0500", "Euro Hot Hatch League", "_240_glt_estate_88"),
        event("eur1000mile_0400", "1000 miles!", "giulia_sprint_s_63"),
        event("eurschvartz_a_0000", "Schwarzwald Liga A", "m3_gtr_alms_01"),
        event("eurschvartz_b_0000", "Schwarzwald Liga B", "_190e_evo2_dtm_92"),
    ] },
];

/// The makers' events, by country. Mini's is on its dealer's page, in the United Kingdom.
#[rustfmt::skip]
pub const MAKERS: [Hall; 7] = [
    Hall { set: "makers-japan", events: &[
        event("jp_daihatsu_copen_0000", "Copen Race", "storia_x4_98"),
        event("jp_daihatsu_midget2_0000", "Midget II Race", "midget_mp5_63"),
        event("jp_honda_typer_0000", "Type R Meeting", "acura_hsc_04"),
        event("jp_honda_civic_0000", "Civic Race", "mugen_motul_civic_87"),
        event("jp_isuzu_0000", "Isuzu Sports Classics", "_117_coupe_68"),
        event("jp_mazda_rotary_0000", "Club \"RE\"", "_110s_67"),
        event("jp_mazda_roadster_0500", "NR-A Roadster Cup", "mazda_suv_concept_05"),
        event("jp_mazda_rx8_0500", "NR-A RX-8 Cup", "rx8_lm_01"),
        event("jp_mitsubishi_evo_0000", "Evolution Meeting", "lancer_1600gsr_rally_74"),
        event("jp_mitsubishi_mirage_0500", "Mirage Cup", "i_concept_03"),
        event("jp_nissan_gtr_0000", "Race of the Red \"R\" Emblem", "nismo_gtr_lm_95"),
        event("jp_nissan_march_0000", "March Brothers", "mm_r_tmv_01"),
        event("jp_nissan_silvia_0000", "Silvia Sisters", "sileighty_xx"),
        event("jp_nissan_z_0000", "Club \"Z\"", "_240zg_71"),
        event("jp_subaru_360_0000", "Subaru 360 Race", "_360_58"),
        event("jp_subaru_4wd_0500", "Stars of Pleiades", "impreza_lm_race_00"),
        event("jp_suzuki_k_0000", "Suzuki K-Car Cup", "concept_s2_03"),
        event("jp_suzuki_concept_0000", "Suzuki Concepts", "gsx_r_4_tmv_01"),
        event("jp_toyota_altezza_0000", "Altezza Race", "altezza_lm_race_00"),
        event("jp_toyota_vitz_0000", "Vitz Race", "vitz_rs_turbo_02"),
    ] },
    Hall { set: "makers-germany", events: &[
        event("de_audi_tt_0300", "Tourist Trophy", "lemans_quattro_03"),
        event("de_audi_a3_0000", "A3 Cup", "pikespeak_quattro_03"),
        event("de_bmw1_0000", "1 Series Trophy", "_2002_turbo_73"),
        event("de_bmw_m_0500", "Club \"M\"", "m3_gtr_str_03"),
        event("de_mercedes_arrow_0000", "Legends of the Silver Arrow", "clk_race_00"),
        event("de_mercedes_sl_0000", "SL Challenge", "_300sl_coupe_54"),
        event("de_opel_speed_0000", "Speedster Trophy", "opel_calibra_race_94"),
        event("de_vw_beetle_0500", "Beetle Cup", "_1100_standard_type11_49"),
        event("de_vw_lupo_0500", "Lupo Cup", "karmann_ghia_type1_1500_68"),
        event("de_vw_gti_0001", "GTi Cup", "golf_gti_76"),
    ] },
    Hall { set: "makers-united-kingdom", events: &[
        event("uk_aston_0000", "Aston Martin Carnival", "db9_03"),
        event("uk_lotus_elise_0500", "Elise Trophy", "elise_type72_01"),
        event("uk_lotus_classic_0500", "Lotus Classics", "elan_s1_62"),
        event("uk_mg_0000", "MG Festival", "mgf_vvc_97"),
        event("uk_triumph_spitfire_0000", "Spitfire Cup", "spitfire_1500_74"),
        event("uk_tvr_0000", "Black Pool Racers", "cerbera_speed12_00"),
        event("de_mini_0000", "Mini Mini Sports Meeting", "mini_marcos_gt_70"),
    ] },
    Hall { set: "makers-united-states", events: &[
        event("us_chev_corvette_0000", "Vette! Vette! Vette!", "corvette_z06_race_63"),
        event("us_chev_camaro_0000", "Camaro Meeting", "camaro_irocz_88"),
        event("us_chry_crossfire_0000", "Crossfire Trophy", "viper_gtsr_00"),
        event("us_saleen_s7_0000", "Saleen S7 Club", "nike_one_04"),
        event("us_shelby_cobra_0000", "Shelby Cobra Cup", "gt350_r_65"),
    ] },
    Hall { set: "makers-france", events: &[
        event("fr_citroen_2cv_0500", "2HP - 2CV Classics", "_2cv_typea_54"),
        event("fr_peugeot_206_0000", "206 Cup", "_205_t16_rally_85"),
        event("fr_renault_clio_0500", "Clio Trophy", "clio_sport_race_00"),
        event("fr_renault_megane_0500", "Megane Cup", "avantime_30_v6_bvm6_02"),
        event("fr_renault_alpine_0500", "Renault Alpine Cup", "alpine_a110_16s_73"),
    ] },
    Hall { set: "makers-italy", events: &[
        event("it_alfa_gta_0000", "GTA Cup", "giulia_sprint_gta_65"),
    ] },
    Hall { set: "makers-korea", events: &[
        event("kr_hyundai_sport_0000", "Hyundai Sports Festival", "clix_concept_01"),
    ] },
];

/// Whether `label` is a championship, by the rule of the game's scripts: the two digits before the last two are not 00.
/// It has a race record unit of its own, beside its races'.
pub fn championship(label: &str) -> bool {
    label.ends_with("00") && !label.ends_with("0000")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_events_are_the_ones_of_the_achievements() {
        let catalogue = &crate::achievements::CATALOGUE;
        for hall in HALLS.iter().chain(&MAKERS) {
            let set = catalogue.set(hall.set).unwrap();
            let labels: Vec<_> = hall.events.iter().map(|e| e.label).collect();
            assert_eq!(set.members, labels, "{}", hall.set);
        }
    }

    #[test]
    fn a_championship_is_told_by_its_label() {
        assert!(championship("pr_tuning_0500") && championship("ex_formula_1500"));
        assert!(!championship("am_sunday_0000") && !championship("en_nur24h_0001"));
    }
}
