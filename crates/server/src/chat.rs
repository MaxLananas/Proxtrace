//! Optional session-local chat transport. No model, execution or persistent transcript.
use std::collections::VecDeque;

pub const LIMIT: usize = 128;
pub const TEXT_LIMIT: usize = 4096;

#[derive(Default)]
pub struct Chat {
    next: u64,
    acknowledged: u64,
    outbound: VecDeque<(u64, String)>,
    incoming: VecDeque<String>,
    pub polled: bool,
}

pub fn valid(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= TEXT_LIMIT
        && !text.chars().any(|c| c.is_control() && c != '\n' && c != '\t')
}

impl Chat {
    pub fn send(&mut self, text: String) -> Result<u64, &'static str> {
        if !valid(&text) { return Err("Message vide, trop long (4096 octets), ou caractères de contrôle interdits."); }
        if self.outbound.len() >= LIMIT { return Err("Boîte pleine : l’agent doit confirmer la lecture des messages."); }
        self.next += 1;
        self.outbound.push_back((self.next, text));
        Ok(self.next)
    }

    /// The cursor acknowledges previously received messages. Retries with the same cursor are safe.
    pub fn poll(&mut self, after: u64) -> Result<Vec<(u64, String)>, &'static str> {
        if after > self.next || after < self.acknowledged { return Err("Curseur invalide ou expiré."); }
        self.acknowledged = after;
        while self.outbound.front().is_some_and(|(id, _)| *id <= after) { self.outbound.pop_front(); }
        self.polled = true;
        Ok(self.outbound.iter().cloned().collect())
    }

    pub fn receive(&mut self, text: String) -> Result<(), &'static str> {
        if !valid(&text) { return Err("Message invalide (4096 octets maximum, sans contrôles terminal)."); }
        if self.incoming.len() >= LIMIT { return Err("Boîte de réception pleine."); }
        self.incoming.push_back(text);
        Ok(())
    }

    pub fn drain(&mut self) -> Vec<String> { self.incoming.drain(..).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_retry_ack_and_bounds() {
        let mut chat = Chat::default();
        assert_eq!(chat.send("Créé à côté 🦀".into()), Ok(1));
        assert_eq!(chat.poll(0).unwrap(), chat.poll(0).unwrap());
        assert!(chat.poll(2).is_err());
        assert!(chat.poll(1).unwrap().is_empty());
        assert!(chat.poll(0).is_err());
        for _ in 0..LIMIT { chat.send("bonjour".into()).unwrap(); }
        assert!(chat.send("plein".into()).is_err());
        chat.receive("Réponse distante".into()).unwrap();
        assert_eq!(chat.drain(), vec!["Réponse distante"]);
        assert!(chat.drain().is_empty());
        assert!(!valid("\x1b[2J"));
        assert!(!valid(&"a".repeat(TEXT_LIMIT + 1)));
    }
}
