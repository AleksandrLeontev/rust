ALTER TABLE tag_attributes RENAME COLUMN code TO attribute;
ALTER TABLE tag_attributes
    RENAME CONSTRAINT tag_attributes_tag_id_code_key TO tag_attributes_tag_id_attribute_key;
ALTER TABLE tag_attributes
    RENAME CONSTRAINT tag_attributes_code_value_check TO tag_attributes_attribute_value_check;
