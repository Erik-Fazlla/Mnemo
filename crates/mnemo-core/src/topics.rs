//! "Main topics" of a set of memos (the weekly digest): the words that come up in clearly more
//! memos than chance would give, ignoring accents, case, common Greek and English words, verbs
//! and spoken filler. Deterministic and offline; no model needed. Short plans share verbs ("add",
//! "track") rather than subjects, so no topic at all is a normal answer.

use crate::search::normalize;
use std::collections::{HashMap, HashSet};

/// Words too common to be a topic. Written normally; they are folded before comparing.
const COMMON_WORDS: &[&str] = &[
    // English: articles, pronouns, prepositions, conjunctions, adverbs
    "the and for that this with you your yours are was were have has had but not from they them then than there
     their theirs what when where which who whom whose how why all any some more most very also into onto out our
     ours its his her hers she him too here only after before because again still other others another same these
     those each every both either neither none nobody nothing nowhere anyone anybody anything anywhere someone
     somebody something somewhere everyone everybody everything everywhere myself yourself himself herself itself
     ourselves yourselves themselves one ones two three four five six seven eight nine ten first second third
     once twice off over under between through during without within against above below across along around
     behind beside besides beyond near toward towards upon until till while since unless although though whether
     however therefore instead otherwise else yet already always never ever often sometimes usually now later soon
     early late just about really maybe perhaps probably actually basically literally simply quite rather pretty
     almost enough even much many few less least lot lots bit little big small new old good better best bad worse
     worst great nice sure right wrong easy hard able own such like okay yeah yes nope well hey hello please thanks
     thank together away back down far long short high low full whole half different important possible",
    // English: verbs that plans and thoughts are made of
    "can could should would will shall may might must ought cannot don doesn didn isn aren wasn weren won wouldn
     couldn shouldn hasn haven hadn ain let lets did does doing done been being get gets got getting gotten give
     gives gave given giving make makes made making take takes took taken taking put puts putting keep keeps kept
     keeping need needs needed want wants wanted think thinks thought thinking know knows knew known going goes
     went gone gonna wanna gotta come comes came coming say says said saying see sees saw seen seeing look looks
     looked looking find finds found finding try tries tried trying use uses used using add adds added adding
     remove removes removed removing change changes changed changing set sets setting start starts started
     starting stop stops stopped stopping begin finish finished finishing end ends ended create creates created
     creating build builds built building write writes wrote written writing read reads reading show shows showed
     shown showing tell tells told telling ask asks asked asking call calls called calling send sends sent sending
     bring brings brought buy buys bought buying check checks checked checking track tracks tracked tracking test
     tests tested testing fix fixes fixed fixing save saves saved saving open opens opened opening close closes
     closed closing move moves moved moving turn turns turned turning run runs ran running work works worked
     working help helps helped helping happen happens happened happening feel feels felt feeling seem seems seemed
     mean means meant become becomes became leave leaves left wait waits waited waiting talk talked talking speak
     learn learned learning decide decided choose chose chosen plan plans planned planning remind reminder
     reminders remember forget forgot forgotten hope guess believe understand explain include includes included
     improve improved implement implemented",
    // English: time and filler nouns
    "thing things stuff way ways kind type sort part parts time times idea ideas note notes memo memos thought
     thoughts example case point reason problem question answer today tomorrow yesterday tonight day days daily
     week weeks weekly month months year years hour hours minute minutes moment morning noon afternoon evening
     night monday tuesday wednesday thursday friday saturday sunday next last people person someone uhm umm hmm",
    // Greek: articles, pronouns, prepositions, conjunctions, adverbs
    "και του της των τον την τους τις στο στη στην στον στα στις στους στου για που πως ότι αλλά όχι ναι αυτό αυτή
     αυτός αυτά αυτές αυτοί αυτόν αυτήν αυτού αυτής αυτών αυτούς εκείνο εκείνη εκείνος εκείνα ένα μια μία ένας έναν
     μιας ενός δύο δυο τρία τρεις τέσσερα πέντε πρώτο πρώτη πρώτα δεύτερο από μετά πριν μου σου μας σας εγώ εσύ
     εμείς εσείς εμένα εσένα εμάς εσάς δεν μην πιο πολύ πολλά πολλοί πολλές πολλή λίγο λίγα λίγη λίγες τώρα λοιπόν
     δηλαδή οπότε επίσης κάτι τίποτα κάποιο κάποια κάποιος κάποιον κάποιες κάποιοι κάποιους κανένα καμία κανείς
     κανένας όλα όλοι όλες όλη όλο όλος όλων κάθε όταν εδώ εκεί ποιο ποια ποιος ποιον γιατί ακόμα ακόμη πάλι ξανά
     μόνο έτσι άλλο άλλη άλλος άλλα άλλες άλλοι άλλον ίδιο ίδια ίδιος όμως ενώ επειδή αφού ώστε μέχρι χωρίς μαζί
     μέσα έξω πάνω κάτω μπροστά πίσω δίπλα γύρω κοντά μακριά ανάμεσα κατά παρά προς αντί πάντα ποτέ συνήθως συχνά
     μερικές μερικά μερικοί φορά φορές ίσως μάλλον σίγουρα βέβαια απλά απλώς πραγματικά ουσιαστικά βασικά τελικά
     αρκετά περίπου σχεδόν τόσο τόσα όσο όσα όσοι πόσο πόσα όπως οποίο οποία οποίος οποίοι οποίες οποίου όπου πού
     αν εάν είτε ούτε μήπως άρα έπειτα ύστερα ήδη σαν εντάξει ωραία καλά καλό καλή καλύτερα καλύτερο μεγάλο μεγάλη
     μικρό μικρή νέο νέα καινούργιο καινούριο διαφορετικό σημαντικό εύκολο δύσκολο σωστά λάθος",
    // Greek: common verbs
    "θέλω θέλει θέλεις θέλουμε θέλουν ήθελα πρέπει έπρεπε μπορώ μπορεί μπορείς μπορούμε μπορούν μπορούσα μπορούσε
     είναι ήταν είμαι είσαι είμαστε είστε έχω έχει έχεις έχουμε έχουν είχα είχε κάνω κάνει κάνεις κάνουμε κάνουν
     έκανα έκανε κάνε γίνει γίνεται γίνονται έγινε δω δει δεις δούμε δουν βλέπω βλέπει είδα πάω πάει πας πάμε πάνε
     πήγα λέω λέει λες λένε είπα είπε πει πεις πούμε πουν ξέρω ξέρει ξέρεις νομίζω νομίζει σκέφτομαι σκέφτηκα
     σκεφτώ βάλω βάλει βάλουμε βάζω βάζει έβαλα βγάλω βγάλει πάρω πάρει πάρουμε παίρνω παίρνει πήρα δώσω δώσει
     δίνω έδωσα βρω βρει βρούμε βρίσκω βρήκα φτιάξω φτιάξει φτιάξουμε φτιάχνω έφτιαξα προσθέσω προσθέσει
     προσθέσουμε αλλάξω αλλάξει αλλάξουμε αλλάζω αγοράσω αγοράσει πάρε στείλω στείλει στέλνω γράψω γράψει γράφω
     διαβάσω διαβάσει διαβάζω ελέγξω τσεκάρω δοκιμάσω δοκιμάσουμε ξεκινήσω ξεκινήσει ξεκινάω τελειώσω τελειώσει
     τελείωσα αρχίσω αρχίσει σταματήσω ανοίξω κλείσω κλείσει μιλήσω ρωτήσω μάθω χρειάζεται χρειάζομαι χρειαστεί
     υπάρχει υπάρχουν φαίνεται λειτουργεί δουλεύει δουλεύω αρέσει προσπαθήσω θυμηθώ θυμάμαι ξεχάσω θύμισε θυμίσου
     θυμήσου υπενθύμιση",
    // Greek: time and filler nouns
    "αύριο σήμερα χθες χτες μεθαύριο απόψε μέρα μέρες ημέρα ημέρες ώρα ώρες λεπτό λεπτά εβδομάδα εβδομάδες μήνα
     μήνας μήνες χρόνο χρόνια πρωί μεσημέρι απόγευμα βράδυ νύχτα δευτέρα τρίτη τετάρτη πέμπτη παρασκευή σάββατο
     κυριακή ιδέα ιδέες σκέψη σκέψεις σημείωση πράγμα πράγματα τρόπο τρόπος θέμα πρόβλημα λόγο λόγος παράδειγμα",
];

/// How many memos must share a word before it counts as a topic: three, or one in ten when there
/// are many. Two memos that share a word are usually chance.
fn needed(memos: usize) -> usize {
    memos.div_ceil(10).max(3)
}

/// Topics of `texts`, most frequent first: (word as usually written, number of memos with it).
/// A word must appear in enough memos (see `needed`) and be at least three letters long.
pub fn topics(texts: &[&str], max: usize) -> Vec<(String, usize)> {
    let common: HashSet<String> = COMMON_WORDS.iter().flat_map(|group| group.split_whitespace()).map(normalize).collect();
    let needed = needed(texts.iter().filter(|t| !t.trim().is_empty()).count());
    // folded word -> (memo count, spellings seen and how often)
    let mut seen: HashMap<String, (usize, HashMap<String, usize>)> = HashMap::new();
    for text in texts {
        let mut in_memo: HashSet<String> = HashSet::new();
        // Apostrophes split too: "don't" -> "don", "Nikos's" -> "Nikos", "απ'το" -> "απ", "το".
        for word in text.split(|c: char| !c.is_alphanumeric()) {
            if word.chars().count() < 3 || word.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let folded = normalize(word);
            if common.contains(&folded) {
                continue;
            }
            let entry = seen.entry(folded.clone()).or_default();
            *entry.1.entry(display_form(word)).or_default() += 1;
            if in_memo.insert(folded) {
                entry.0 += 1;
            }
        }
    }
    let mut out: Vec<(String, usize, usize)> = seen
        .into_values()
        .filter(|(n, _)| *n >= needed)
        .map(|(n, spellings)| {
            let mentions: usize = spellings.values().sum();
            let word = spellings.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))).map(|s| s.0).unwrap_or_default();
            (word, n, mentions)
        })
        .collect();
    // Most memos first, then most mentions, then alphabetical (ignoring case).
    out.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    out.into_iter().take(max).map(|(w, n, _)| (w, n)).collect()
}

/// Lowercase, except words that are written capitalised mid-sentence (names: Nikos, Obsidian)
/// keep their capital.
fn display_form(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) if first.is_uppercase() && chars.clone().all(|c| !c.is_uppercase()) => word.to_string(),
        _ => word.to_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_memos_not_mentions_and_ignores_accents_and_common_words() {
        let memos = [
            "Η τιμολόγηση για τον πελάτη, και πάλι η τιμολόγηση",
            "Πρέπει να δω την τιμολογηση και το dashboard",
            "Τιμολόγηση: έτοιμη",
            "The dashboard needs a better chart",
            "New dashboard colours",
            "Milk milk milk",
        ];
        let t = topics(&memos, 5);
        assert_eq!(t, vec![("τιμολόγηση".to_string(), 3), ("dashboard".to_string(), 3)]);
    }

    #[test]
    fn keeps_names_capitalised_and_skips_filler_and_numbers() {
        let memos = [
            "Call Nikos about the 2026 budget",
            "Nikos's budget is fine, okay",
            "λοιπόν, 2026 ξανά με Nikos",
            "okay, 2026 budget",
        ];
        let t = topics(&memos, 5);
        assert_eq!(t, vec![("budget".to_string(), 3), ("Nikos".to_string(), 3)]);
    }

    /// The first real week: 17 short plans gave "track", "add" and "itself", each in two memos.
    #[test]
    fn short_plans_that_share_only_verbs_have_no_topics() {
        let mut memos = vec![
            "Add a dark theme to the app itself",
            "Track how much water I drink",
            "Add sugar to the shopping list",
            "Track the parcel, the site updates itself",
        ];
        memos.extend(["Pay rent", "Dentist", "Book flights", "Clean garage", "Gift for Maria", "Gym", "Haircut"]);
        memos.extend(["Passport photo", "Charge camera", "Recipe", "Water plants", "Car wash", "Library card"]);
        assert_eq!(memos.len(), 17);
        assert!(topics(&memos, 6).is_empty(), "{:?}", topics(&memos, 6));
        // However often they come up, these never become topics.
        let often = vec!["add track itself don't don\u{2019}t προσθέσω θέλω κάποιο"; 8];
        assert!(topics(&often, 6).is_empty(), "{:?}", topics(&often, 6));
    }

    #[test]
    fn a_subject_that_keeps_coming_back_is_a_topic() {
        let memos = [
            "Add a widget to the website",
            "Website: fix the contact form",
            "Ask Nikos about the website",
            "Buy milk",
            "Call mum",
        ];
        assert_eq!(topics(&memos, 6), vec![("website".to_string(), 3)]);
    }

    #[test]
    fn more_memos_raise_the_bar() {
        assert_eq!((needed(0), needed(17), needed(30), needed(31), needed(80)), (3, 3, 3, 4, 8));
        let mut memos = vec!["website"; 3];
        memos.extend(vec!["dentist"; 5]);
        memos.extend(vec!["x"; 40]);
        assert_eq!(topics(&memos, 6), vec![("dentist".to_string(), 5)]);
    }

    #[test]
    fn empty_input_gives_no_topics() {
        assert!(topics(&[], 5).is_empty());
    }
}
